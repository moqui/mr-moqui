#!/usr/bin/env python3
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
"""The Android app's exit checks MD6 on the emulator (plans/Mobile-Desktop-Exit-Checks.md MD6), over the WebView's DevTools
socket of a debug build, Android's own UI (uiautomator) and a host Chromium, as scripts/android-md6.sh runs it once its
two servers (mr-boss's acceptance spec MobileAndroidFixtures: md6.droid with a password and single-use codes, md6.peer,
their rooms and mail) serve, its relay (scripts/android_drop_relay.py) stands between the app and the first server, and
the app is installed with its data cleared:

- sign-in: md6.droid signed in on the first server with a code (the walk's start, and again after md6-11);
- prep: the crypto devices, a message from md6.peer in each room (sealed in MD6 Sealed), the rooms and a thread read;
- md4-2, md4-3, md4-4, md4-5, md4-8, md5-1, md5-5, md5-6 (MD6 check 4, MD4's and MD5's checks on the phone): offline is
  airplane mode with the relay cut (the app's connection through `adb reverse` outlives airplane mode), a restart is
  the app swiped away from the recent apps and opened again, a lost answer the relay dropping the answers of POSTs;
- md6-5: the process ended mid-queue (`run-as kill -9`), and a send by WorkManager with the app swiped away;
- md6-6: a second account on the second server; a switch each way;
- md6-7: a PIN lock; rings by UnifiedPush (ntfy): the time to the ring, Answer over the lock screen and the audio each
  way, the hang-up, Decline with the app swiped away, the caller's cancel, Doze (and DebugRingReceiver's ring, which an
  account with push keys drops);
- md6-11: revocation while offline with an item queued;
- md6-12 (with --upgrade-apk): an upgrade over the installed app keeping its data.
MD6 checks 2 (a fresh install's first open offline), 3's questions (a fresh install), 9 (an encrypted call), 10 (Wi-Fi
off in a call) and 13 (startup and memory) are done by hand (docs/ui/Mobile-Client.md, Tests).

Each check keeps its evidence (screen.png, logcat.txt, note.txt) in --evidence/<NN-label>/, and its result (pass,
differs, or what failed) is printed at the end. A check that fails stops the walk unless --keep-going.

    python3 -P android-md6.py --serial S --adb ADB --devtools PORT --server PORT --relay PORT --relay-mode FILE \
        --server2 PORT --browser-devtools PORT --evidence DIR [--steps md6-2,md6-3,...]
"""
import argparse
import base64
import json
import os
import re
import subprocess
import sys
import time
import urllib.request
import xml.etree.ElementTree as ElementTree

import websocket

args = argparse.ArgumentParser()
args.add_argument("--serial", required=True)
args.add_argument("--adb", required=True)
args.add_argument("--devtools", type=int, required=True)
args.add_argument("--server", type=int, required=True, help="the first server's port, as this machine reaches it")
args.add_argument("--relay", type=int, required=True, help="the relay's port, the first account's server for the app")
args.add_argument("--relay-mode", required=True, help="the relay's mode file (pass, drop, cut)")
args.add_argument("--server2", type=int, required=True, help="the second server's port (the app reaches it as is)")
args.add_argument("--browser-devtools", type=int, required=True)
args.add_argument("--evidence", required=True)
args.add_argument("--steps", default="")
args.add_argument("--upgrade-apk", default="")
args.add_argument("--server-log", default="", help="the first server's log, for the retries it answered duplicate")
args.add_argument("--keep-going", action="store_true")
args.add_argument("--codes-used", default="0,0", help="the single-use codes each server's md6.droid has used already")
opts = args.parse_args()
# as android-md6.sh: the walk clears the app's data, turns the network off and on, sets a screen lock and forces Doze
if not opts.serial.startswith("emulator-") and os.environ.get("MOQUI_MD6_ANY_DEVICE") != "1":
    sys.exit(f"{opts.serial} is not an emulator: the walk turns the network off and on, sets and clears a screen lock "
             "and forces Doze; MOQUI_MD6_ANY_DEVICE=1 runs it there all the same")

started = time.time()
APP = "org.moqui.mobile"
PASSWORD = "Md6Droid1!!"
PHONE_USER = "md6.droid"
PEER_USER = "md6.peer"
PEER_MAIL = "md6.peer@md6.example.invalid"
SERVER1 = f"http://localhost:{opts.relay}"
SERVER2 = f"http://localhost:{opts.server2}"
HOST1 = f"http://127.0.0.1:{opts.server}"
CODES = [str(70610001 + i) for i in range(12)]
UI_DUMP = "/sdcard/md6-walk-ui.xml"
CHAT = "/apps/Comms/Chat/"
MAIL = "/apps/Comms/Inbox/Mail/"
results = []
T = time.strftime("%H%M%S")
SERVER_LOG = opts.server_log
codes_used = dict(zip((1, 2), (int(n) for n in opts.codes_used.split(","))))


class Failed(Exception):
    pass


def say(text):
    print(f"[{time.time() - started:7.1f}s] {text}", flush=True)


def fail(text):
    raise Failed(text)


def adb(*command, check=True, timeout=90):
    done = subprocess.run([opts.adb, "-s", opts.serial, *command], capture_output=True, text=True, timeout=timeout)
    if check and done.returncode != 0:
        fail(f"adb {' '.join(command)}: {done.stderr.strip() or done.stdout.strip()}")
    return done.stdout


step_no = len(os.listdir(opts.evidence)) if os.path.isdir(opts.evidence) else 0


def keep(label, note):
    """The step's evidence: the screen, the logcat since the last step, and what the step saw."""
    global step_no
    step_no += 1
    folder = os.path.join(opts.evidence, f"{step_no:02d}-{label}")
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, "screen.png"), "wb") as out:
        out.write(subprocess.run([opts.adb, "-s", opts.serial, "exec-out", "screencap", "-p"], capture_output=True, timeout=60).stdout)
    with open(os.path.join(folder, "logcat.txt"), "w") as out:
        out.write(adb("logcat", "-d", "-v", "threadtime", check=False))
    adb("logcat", "-c", check=False)
    with open(os.path.join(folder, "note.txt"), "w") as out:
        out.write(f"time: {time.strftime('%Y-%m-%dT%H:%M:%S%z')}\n{note}\n")
    return folder


def passed(label, note):
    results.append((label, "pass", note))
    say(f"PASS {label}: {note}")
    keep(label, "PASS: " + note)


def differs(label, note):
    """A check whose result differs from what the exit check says: kept and reported; the walk goes on and ends failed."""
    results.append((label, "differs", note))
    say(f"DIFFERS {label}: {note}")
    keep(label, "DIFFERS: " + note)


# ---- DevTools: the app's page and the browser's ----


class Page:
    """A page over a DevTools socket: the app's WebView (adb forward to its socket) or the host Chromium."""

    def __init__(self, port, phone):
        self.port, self.phone, self.ws, self.next_id = port, phone, None, 0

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


phone = Page(opts.devtools, True)
browser = Page(opts.browser_devtools, False)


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
    adb("shell", "uiautomator", "dump", UI_DUMP, check=False)
    raw = adb("exec-out", "cat", UI_DUMP, check=False)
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
                      "x": (x1 + x2) // 2, "y": (y1 + y2) // 2})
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


# ---- the network, the app's process ----


def relay(mode):
    with open(opts.relay_mode, "w") as out:
        out.write(mode)


def default_network():
    active = adb("shell", "dumpsys", "connectivity", check=False)
    line = next((line for line in active.splitlines() if "Active default network" in line), "")
    return line.split(":", 1)[-1].strip() or "?"


def network(on):
    """The phone offline (airplane mode, Wi-Fi and data off, and the relay to the first server cut, which `adb reverse`
    would otherwise still carry) or online again; waits for Android to say so."""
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


def start_app():
    out = adb("shell", "am", "start", "-W", "-n", f"{APP}/.MainActivity")
    time.sleep(2)
    phone.connect()
    return out


def restart(what):
    """Swiped away and opened again: the shell's document ready."""
    gone = swipe_away()
    if not gone:
        say(f"{what}: the process was still there after the swipe; ended with kill -9")
        pid = app_pid()
        if pid:
            adb("shell", "run-as", APP, "kill", "-9", pid, check=False)
        time.sleep(1)
    start_app()
    phone.wait("the shell after the restart", "!!(window.moquiDesktop && moqui.webrootVue && document.querySelector('.q-layout'))", 60)
    return gone


# ---- the shell's screens ----


def to_shell():
    """Back to the shell when a server page shows (its button back to the app)."""
    if phone.evaluate("location.origin") != "http://moqui-shell.localhost":
        phone.evaluate("moquiDesktop.backToShell().then(() => true, () => false)")
        time.sleep(2)
        phone.connect()
        phone.wait("the shell again", "location.origin === 'http://moqui-shell.localhost' && !!(window.moqui && moqui.webrootVue)", 30)


def shell_go(path):
    to_shell()
    phone.evaluate(f"moqui.webrootVue.setUrl({json.dumps(path)})")
    time.sleep(1.5)


def is_offline():
    return bool(phone.evaluate("!!document.querySelector('.m-shell-offline')"))


def open_room(name, room_id=None):
    if room_id:
        # by its link: a room the user was taken out of is not listed
        shell_go(f"/qapps/Comms/Chat?chatRoomId={room_id}")
        phone.wait(f"the room {name} shown", f"document.body.innerText.includes({json.dumps(name)})", 30)
        time.sleep(2)
        return
    shell_go("/qapps/Comms/Chat")
    phone.wait(f"the room {name} listed", f"!![...document.querySelectorAll('.m-chat-home-row, .q-item--clickable')].find((r) => r.innerText.includes({json.dumps(name)}))", 30)
    phone.evaluate(f"[...document.querySelectorAll('.m-chat-home-row, .q-item--clickable')].find((r) => r.innerText.includes({json.dumps(name)})).click()")
    phone.wait(f"the room {name} open", f"!!document.querySelector('.m-chat-composer') && document.body.innerText.includes({json.dumps(name)})", 30)


def room_texts():
    return phone.evaluate("[...document.querySelectorAll('.m-chat-msg')].map((m) => m.innerText.trim())") or []


def compose_text(text, send=True):
    """`text` typed in the open room's composer, in place of what it held (a draft), then sent unless `send` is false."""
    phone.evaluate("(() => { const el = document.querySelector('.m-chat-composer [contenteditable]'); if (!el) return false; el.focus();"
                   " document.execCommand('selectAll'); document.execCommand('delete'); return true; })()")
    phone.insert(".m-chat-composer [contenteditable]", text)
    if send:
        time.sleep(0.3)
        clicked = phone.evaluate("(() => { const b = document.querySelector('.m-chat-composer button[aria-label=Send]'); if (b) b.click(); return !!b; })()")
        if not clicked:
            fail("the composer's Send")


def outbox():
    got = phone.evaluate("moquiDesktop.outbox.list().then((l) => l, (e) => ({ __error: String(e.message || e) }))")
    if isinstance(got, dict):
        fail(f"the outbox's list: {got}")
    return got or []


def outbox_summary():
    return [{"kind": op.get("kind"), "state": op.get("state"), "error": op.get("error")} for op in outbox()]


def wait_outbox_empty(timeout):
    return phone.wait("the outbox emptied", lambda: (lambda ops: {"empty": True} if not ops else None)(outbox()), timeout)


def phone_get(path, params=None):
    """A GET of the account's server as the app's shell makes it (the user's own data), online."""
    got = phone.evaluate(f"moqui.request({json.dumps(path)}, {{ params: {json.dumps(params or {})} }}).then((r) => r.json || null, (e) => ({{ __error: e.status || String(e) }}))")
    if isinstance(got, dict) and "__error" in got:
        fail(f"the phone's GET {path}: {got['__error']}")
    return got


def room_ids():
    rooms = phone_get(CHAT + "chatData")["roomList"]
    return {room["roomName"]: room["chatRoomId"] for room in rooms}


def server_messages(room_id, as_page=None):
    """The room's messages as the server has them (the peer's browser reads them; a sealed one has no text)."""
    page = as_page or browser
    got = page.evaluate(f"""moqui.request('/apps/BasicComms/Chat/timeline', {{ params: {{ chatRoomId: {json.dumps(room_id)}, limit: 100 }} }})
        .then((r) => ((r.json || {{}}).eventList || []).filter((e) => e.type === 'message').map((e) => ({{ seq: e.eventSeq, text: e.bodyText || '',
            encrypted: !!e.encrypted, sender: e.senderUserId, clientRef: e.clientRef || null, edited: !!e.editedDate,
            reactions: (e.reactions || []).map((x) => x.key + ':' + (x.count || (x.userIds || []).length)) }})), (e) => ({{ __error: e.status || String(e) }}))""")
    if isinstance(got, dict) and "__error" in got:
        fail(f"the room {room_id} on the server: {got['__error']}")
    return got


def count_text(messages, text):
    return sum(1 for m in messages if text in m["text"])


# ---- the sign-ins ----


def next_code(server=1):
    if codes_used[server] >= len(CODES):
        fail(f"no single-use code left on server {server}")
    codes_used[server] += 1
    return CODES[codes_used[server] - 1]


def sign_in_api(server_url, server=1):
    phone.wait("the shell's bridge", "!!(window.moquiDesktop && moquiDesktop.signIn)", 60)
    signed = phone.evaluate("moquiDesktop.signIn(" + json.dumps({"server": server_url, "username": PHONE_USER, "password": PASSWORD,
                            "code": next_code(server), "deviceMode": "personal"}) + ").then((a) => JSON.stringify(a || 'ok'), (e) => 'error: ' + String(e && (e.message || e)))")
    if str(signed).startswith("error") or "signed-in" not in str(signed):
        fail(f"sign-in as {PHONE_USER} at {server_url}: {signed}")
    phone.wait("the shell signed in", "!!(moqui.webrootVue && document.querySelector('.q-layout') && !document.querySelector('.m-shell-sign-in'))", 60)


def browser_sign_in():
    browser.connect()
    browser.evaluate(f"location.href = {json.dumps(HOST1 + '/Login')}")
    time.sleep(2)
    browser.connect()
    status = browser.evaluate(f"fetch('/Login/login', {{ method: 'POST', body: new URLSearchParams({json.dumps({'username': PEER_USER, 'password': PASSWORD})}) }}).then((r) => r.status)")
    browser.evaluate("location.href = '/qapps/BasicComms/Chat'")
    time.sleep(3)
    browser.connect()
    browser.wait("the browser signed in as md6.peer, in Chat", "!!(window.moqui && moqui.webrootVue && moqui.webrootVue.userId)", 60)
    return status


# ---- the checks ----

state = {}
STEPS = {}


def prep():
    """What the offline checks read: the peer's crypto device and a message in each room from the peer, the phone's
    crypto device, its own message in the sealed room, the rooms and a thread read on the phone."""
    browser_sign_in()
    state["rooms"] = ids = room_ids()
    state["phone_user"] = phone.evaluate("moqui.webrootVue.userId || (moqui.chat && moqui.chat.me)")
    state["peer_user"] = browser.evaluate("moqui.webrootVue.userId")
    # the phone's crypto device: made when Chat opens
    shell_go("/qapps/Comms/Chat")
    phone.wait("the phone's crypto device", "window.moqui && moqui.crypto && moqui.crypto.ensureDevice ? moqui.crypto.ensureDevice().then(() => true, (e) => ({ __error: String(e) })) : null", 90)
    browser.wait("the peer's crypto device", "moqui.crypto.ensureDevice().then(() => true, (e) => ({ __error: String(e) }))", 90)
    members = [state["phone_user"], state["peer_user"]]
    sealed = browser.evaluate(f"""moqui.chat.sealMessage({json.dumps(ids['MD6 Sealed'])}, {json.dumps(members)}, '<p>Sealed from the peer</p>', [])
        .then((p) => moqui.request('/apps/BasicComms/Chat/send', {{ method: 'POST', params: Object.assign({{ chatRoomId: {json.dumps(ids['MD6 Sealed'])}, clientRef: moqui.chat.newClientRef() }}, p) }}))
        .then((r) => (r.json || {{}}).eventSeq || 'sent', (e) => ({{ __error: String(e.message || e.status || e) }}))""")
    if isinstance(sealed, dict):
        fail(f"the peer's sealed message: {sealed}")
    for name in ("MD6 Plain", "MD6 Second"):
        browser.evaluate(f"""moqui.request('/apps/BasicComms/Chat/send', {{ method: 'POST', params: {{ chatRoomId: {json.dumps(ids[name])},
            body: '<p>From the peer in {name}</p>', clientRef: moqui.chat.newClientRef() }} }}).then((r) => r.status)""")
    open_room("MD6 Sealed")
    phone.wait("the peer's sealed message decrypted on the phone", "document.body.innerText.includes('Sealed from the peer')", 60)
    compose_text("Sealed from the phone")
    phone.wait("the phone's sealed message shown", "document.body.innerText.includes('Sealed from the phone')", 30)
    open_room("MD6 Second")
    open_room("MD6 Plain")
    phone.wait("the peer's message in MD6 Plain", "document.body.innerText.includes('From the peer in MD6 Plain')", 30)
    shell_go("/qapps/Comms/Inbox/Mail")
    phone.wait("the Inbox's threads", "document.body.innerText.includes('MD6 thread one')", 30)
    open_thread("MD6 thread one")
    keep("prep", f"rooms {ids}; phone {state['phone_user']}, peer {state['peer_user']}; sealed and plain messages, a thread read")


def open_thread(subject):
    clicked = phone.evaluate(f"""(() => {{ const row = [...document.querySelectorAll('.m-inbox .q-item, .m-inbox [role=listitem], .m-inbox-row')]
        .find((r) => r.innerText.includes({json.dumps(subject)})); if (row) row.click(); return !!row; }})()""")
    if not clicked:
        fail(f"the thread {subject} in the Inbox")
    phone.wait(f"the thread {subject} open", f"(() => {{ const m = {vm('MailInbox')}; return m && m.thread && !m.loadingThread; }})()", 30)


def context():
    """The rooms and users, read once a run (the browser signed in as md6.peer again when its session is gone)."""
    if state.get("rooms"):
        return
    browser.connect()
    signed = browser.evaluate("!!(window.moqui && moqui.webrootVue && moqui.webrootVue.userId) && moqui.request('/apps/BasicComms/Chat/chatData').then(() => true, () => false)")
    if signed is not True:
        browser_sign_in()
    state["rooms"] = room_ids()
    state["phone_user"] = phone.evaluate("moqui.webrootVue.userId")
    state["peer_user"] = browser.evaluate("moqui.webrootVue.userId")


def compose_vm():
    return vm("MailCompose")


def compose(to, subject, body, file_bytes=0, send=True):
    """A message written in the shell's Compose (its component, as its fields and Send do), with a file of `file_bytes`
    when given, then sent (or left as it is). Answers what Send answered."""
    shell_go("/qapps/Comms/Inbox/Compose")
    phone.wait("Compose ready", f"(() => {{ const c = {compose_vm()}; return c && c.state === 'ready'; }})()", 30)
    return compose_fill(to, subject, body, file_bytes, send)


def compose_fill(to, subject, body, file_bytes=0, send=True):
    phone.evaluate(f"""(() => {{ const c = {compose_vm()}; if ({json.dumps(to)}) c.addChip('to', {json.dumps(to)});
        c.draft.subject = {json.dumps(subject)}; c.draft.body = {json.dumps('<p>' + body + '</p>')}; return true; }})()""")
    if file_bytes:
        picked = phone.evaluate(f"""(() => {{ const c = {compose_vm()}; const bytes = new Uint8Array({file_bytes});
            for (let i = 0; i < bytes.length; i++) bytes[i] = (i * 31 + 7) & 255;
            c.onPicked([new File([bytes], 'md6-{file_bytes}.bin', {{ type: 'application/octet-stream' }})]); return true; }})()""")
        if picked is not True:
            fail(f"the file picked in Compose: {picked}")
        phone.wait("the file taken by Compose", f"(() => {{ const c = {compose_vm()}; return c && !c.uploading && ((c.queued || []).length + (c.draft.attachments || []).length) > 0; }})()", 60)
    if not send:
        return None
    got = phone.evaluate(f"""(() => {{ const c = {compose_vm()}; return Promise.resolve(c.send()).then(() => ({{ sent: c.sent, note: c.offlineNote,
        error: c.error, notes: [...document.querySelectorAll('.q-notification')].map((n) => n.innerText) }}), (e) => ({{ __error: String(e && (e.message || e)) }})); }})()""")
    time.sleep(2)
    return got


def mail_view(view):
    shell_go(f"/qapps/Comms/Inbox/Mail?view={view}")
    phone.wait(f"Mail's {view}", f"(() => {{ const m = {vm('MailInbox')}; return m && m.params && m.params.view === {json.dumps(view)} && !m.loading; }})()", 30)
    time.sleep(1)
    return phone.evaluate(f"(() => {{ const m = {vm('MailInbox')}; return (m.threads || []).map((t) => ({{ key: t.rowKey, subject: t.subject, status: t.statusId || null, files: t.attachmentCount || t.hasAttachments || null }})); }})()") or []


def server_mail(view):
    """The account's mail of `view` (sent, drafts, inbox, archive) as the server answers the phone, online."""
    got = phone_get(MAIL + "threads", {"view": view, "limit": 50})
    return [{"subject": t.get("subject"), "status": t.get("statusId"), "files": t.get("hasAttachment"), "threadId": t.get("threadId"),
             "store": t.get("store")} for t in (got or {}).get("threadList") or []]


def inbox_outbox_text():
    return phone.evaluate("(() => { const card = document.querySelector('.m-inbox-outbox'); return card ? card.innerText : ''; })()") or ""


def md4_2():
    """MD4-2: rooms read (one encrypted), a folder and a thread, a chat draft and a Compose draft; offline, swiped away
    and opened: all there."""
    context()
    open_room("MD6 Plain")
    compose_text("A chat draft kept offline", send=False)
    time.sleep(1.5)
    saved = compose("md6.peer@md6.example.invalid", "MD6 draft kept", "A draft started online.", send=False)
    # Close (its "Save and close"), as a person leaves a draft
    phone.evaluate(f"(() => {{ const c = {compose_vm()}; return c.save(true).then(() => c.close()).then(() => true); }})()")
    time.sleep(2)
    drafts_online = server_mail("drafts")
    shell_go("/qapps/Comms/Inbox/Mail")
    keep("md4-2-online", f"chat draft typed in MD6 Plain; Compose draft saved; the server's drafts {drafts_online}")
    if network(False) != "none":
        fail("offline: Android still has a default network")
    gone = restart("md4-2")
    offline = phone.wait("the shell's offline chip", "!!document.querySelector('.m-shell-offline')", 60)
    seen = {}
    open_room("MD6 Sealed")
    seen["sealed"] = phone.wait("the sealed room's messages decrypted offline", "(() => { const t = document.body.innerText; return t.includes('Sealed from the peer') && t.includes('Sealed from the phone') ? true : null; })()", 60)
    keep("md4-2-sealed-offline", f"offline after a swipe (process ended by the swipe: {gone}); MD6 Sealed: {room_texts()}")
    open_room("MD6 Plain")
    seen["plain"] = room_texts()
    seen["chat_draft"] = phone.evaluate("(document.querySelector('.m-chat-composer [contenteditable]') || {}).innerText || ''")
    keep("md4-2-plain-offline", f"MD6 Plain offline: {seen['plain']}; its composer: {seen['chat_draft']!r}")
    shell_go("/qapps/Comms/Inbox/Mail")
    phone.wait("the Inbox offline", "document.body.innerText.includes('MD6 thread one')", 30)
    open_thread("MD6 thread one")
    seen["thread"] = phone.evaluate(f"(() => {{ const m = {vm('MailInbox')}; return m.thread ? (m.thread.subject || true) : null; }})()")
    keep("md4-2-thread-offline", f"the Inbox and the thread offline: {seen['thread']}")
    drafts = mail_view("drafts")
    seen["drafts"] = [d["subject"] for d in drafts]
    keep("md4-2-drafts-offline", f"Drafts offline: {seen['drafts']}")
    network(True)
    missing = []
    if "A chat draft kept offline" not in seen["chat_draft"]:
        missing.append("the chat draft")
    if not any("From the peer in MD6 Plain" in t for t in seen["plain"]):
        missing.append("MD6 Plain's messages")
    if "MD6 draft kept" not in seen["drafts"]:
        missing.append("the Compose draft in Drafts")
    if missing:
        differs("md4-2", f"offline after a restart, missing: {', '.join(missing)} (seen {json.dumps(seen)[:600]})")
    else:
        passed("md4-2", f"offline (airplane mode, the relay cut) after a swipe: the offline chip; the sealed room decrypted; MD6 Plain's messages and the chat draft; the Inbox and a thread; Drafts has the Compose draft")


def chat_attach():
    """The open room's Attach files pressed, as a person does: what the page says (its notifications)."""
    phone.evaluate("(() => { document.querySelectorAll('.q-notification').forEach((n) => n.remove()); return true; })()")
    clicked = phone.evaluate("(() => { const b = document.querySelector('.m-chat-composer button[aria-label=\"Attach files\"]'); if (b) b.click(); return !!b; })()")
    time.sleep(1.5)
    notes = phone.evaluate("[...document.querySelectorAll('.q-notification')].map((n) => n.innerText.replace(/\\s+/g, ' ').trim())")
    return clicked, notes


def mail_files(subject, view="sent"):
    """The files of each message of the thread `subject` in `view` as the server has them: [[name, size], ...]."""
    row = next((t for t in server_mail(view) if t["subject"] == subject), None)
    if not row:
        return None
    thread = phone_get(MAIL + "thread", {"store": row["store"] or "email", "threadId": row["threadId"]})
    return [[[f.get("name"), f.get("size")] for f in m.get("attachmentList") or []] for m in thread["thread"]["messageList"]]


def thread_action(subject, action):
    """A thread of the open Mail list opened and `action` (archive, read, unread) done on it, as its buttons do."""
    open_thread(subject)
    phone.evaluate(f"(() => {{ const m = {vm('MailInbox')}; m.threadAction({json.dumps(action)}); return true; }})()")
    time.sleep(1.5)


def pending_rows():
    return phone.evaluate("[...document.querySelectorAll('.m-chat-pending')].map((p) => ({ status: p.dataset.pending, text: p.innerText.trim() }))") or []


def md4_3():
    """MD4-3: offline, a chat message, one with a file, a room read, a mail with a file and a thread archived; a restart
    offline shows each queued; online each is made once."""
    context()
    ids = state["rooms"]
    # something unread in MD6 Second, to read offline
    browser.evaluate(f"""moqui.request('/apps/BasicComms/Chat/send', {{ method: 'POST', params: {{ chatRoomId: {json.dumps(ids['MD6 Second'])},
        body: '<p>Unread in MD6 Second {T}</p>', clientRef: moqui.chat.newClientRef() }} }}).then((r) => r.status)""")
    # MD6 thread two in the Inbox (an earlier run archived it)
    if "MD6 thread two" in [m["subject"] for m in server_mail("archive")]:
        mail_view("archive")
        thread_action("MD6 thread two", "unarchive")
    mail_view("inbox")
    shell_go("/qapps/Comms/Chat")
    phone.wait("the peer's new message in Chat's room list", f"document.body.innerText.includes('Unread in MD6 Second {T}')", 60)
    time.sleep(2)
    if network(False) != "none":
        fail("offline: Android still has a default network")
    phone.wait("the shell offline", "!!document.querySelector('.m-shell-offline') || (moqui.connection && moqui.connection.offline)", 60)
    seen = {}
    open_room("MD6 Plain")
    compose_text(f"MD4-3 queued chat message {T}")
    time.sleep(1)
    seen["chat_file"] = chat_attach()
    keep("md4-3-chat-offline", f"in MD6 Plain offline: a message sent; a file picked: {seen['chat_file']}; pending rows {pending_rows()}")
    open_room("MD6 Second")
    phone.wait("MD6 Second's unread message", f"document.body.innerText.includes('Unread in MD6 Second {T}')", 30)
    time.sleep(2)
    seen["mail_send"] = compose(PEER_MAIL, f"MD4-3 queued mail {T}", "Sent offline with a file.", file_bytes=300 * 1024)
    shell_go("/qapps/Comms/Inbox/Mail")
    phone.wait("the Inbox offline", "document.body.innerText.includes('MD6 thread two')", 30)
    thread_action("MD6 thread two", "archive")
    seen["inbox_after_archive"] = [t["subject"] for t in mail_view("inbox")]
    seen["outbox"] = outbox_summary()
    keep("md4-3-queued", f"queued offline: Compose's send {seen['mail_send']}; the Inbox after the archive {seen['inbox_after_archive']}; the outbox {seen['outbox']}")
    restart("md4-3")
    phone.wait("the shell offline after the restart", "!!document.querySelector('.m-shell-offline')", 60)
    seen["outbox_restart"] = outbox_summary()
    shell_go("/qapps/Comms/Inbox/Mail")
    time.sleep(2)
    seen["inbox_outbox_card"] = inbox_outbox_text()
    seen["inbox_restart"] = [t["subject"] for t in mail_view("inbox")]
    keep("md4-3-inbox-restart", f"offline after a restart: the Inbox's outbox {seen['inbox_outbox_card']!r}; the Inbox {seen['inbox_restart']}")
    open_room("MD6 Plain")
    time.sleep(1)
    seen["pending_restart"] = pending_rows()
    keep("md4-3-room-restart", f"offline after a restart: MD6 Plain's pending rows {seen['pending_restart']}; the outbox {seen['outbox_restart']}")
    network(True)
    went = phone.wait("the outbox sent", lambda: (lambda ops: {"left": ops} if not [o for o in ops if o["state"] not in ("failed", "conflict", "held")] else None)(outbox_summary()), 180)
    time.sleep(3)
    plain = server_messages(ids["MD6 Plain"])
    sent = server_mail("sent")
    archived = server_mail("archive")
    inbox = server_mail("inbox")
    second_read = phone.evaluate(f"moqui.request({json.dumps(CHAT + 'chatData')}).then((r) => (r.json.roomList.find((x) => x.chatRoomId === {json.dumps(ids['MD6 Second'])}) || {{}}).unreadCount)")
    seen["online"] = {"left": went["left"], "plain_count": count_text(plain, f"MD4-3 queued chat message {T}"),
                      "sent": [m for m in sent if m["subject"] == f"MD4-3 queued mail {T}"], "archived": [m["subject"] for m in archived],
                      "inbox": [m["subject"] for m in inbox], "second_unread": second_read}
    keep("md4-3-online", f"online: {json.dumps(seen['online'])}")
    problems = []
    if seen["online"]["plain_count"] != 1:
        problems.append(f"the chat message is in the room {seen['online']['plain_count']} times")
    if len(seen["online"]["sent"]) != 1:
        problems.append(f"the mail is in Sent {len(seen['online']['sent'])} times")
    else:
        seen["online"]["sent_files"] = mail_files(f"MD4-3 queued mail {T}")
        if seen["online"]["sent_files"] != [[[f"md6-{300 * 1024}.bin", 300 * 1024]]]:
            problems.append(f"the sent mail's files are {seen['online']['sent_files']}, not its one 300 KB file")
    if "MD6 thread two" in seen["online"]["inbox"]:
        problems.append("the thread is still in the Inbox")
    if second_read:
        problems.append(f"MD6 Second still counts {second_read} unread")
    if not any(f"MD4-3 queued mail {T}" in t for t in [seen["inbox_outbox_card"]]):
        problems.append("the Inbox's outbox did not list the mail after the restart")
    if "MD6 thread two" in seen["inbox_after_archive"]:
        problems.append("the thread did not leave the Inbox at once offline")
    if problems:
        differs("md4-3", "; ".join(problems) + f" (seen {json.dumps(seen)[:900]})")
    else:
        passed("md4-3", f"offline: chat message queued, file {seen['chat_file']}, room read, mail with a 300 KB file in the Inbox's outbox, thread archived at once; after a restart offline still queued; online each made once (chat 1, Sent 1 with its file, thread archived, room read)")


def md4_4():
    """MD4-4: a draft saved online, reopened offline from Drafts, changed and sent: one message in Sent, none in Drafts."""
    context()
    compose(PEER_MAIL, f"MD4-4 reopened draft {T}", "Saved online.", send=False)
    # Close (its "Save and close"), as a person leaves a draft
    phone.evaluate(f"(() => {{ const c = {compose_vm()}; return c.save(true).then(() => c.close()).then(() => true); }})()")
    time.sleep(2)
    phone.wait("the draft in Drafts online", lambda: f"MD4-4 reopened draft {T}" in [d["subject"] for d in mail_view("drafts")] or None, 60)
    if network(False) != "none":
        fail("offline: Android still has a default network")
    phone.wait("the shell offline", "!!document.querySelector('.m-shell-offline') || (moqui.connection && moqui.connection.offline)", 60)
    drafts = mail_view("drafts")
    row = next((d for d in drafts if d["subject"] == f"MD4-4 reopened draft {T}"), None)
    if not row:
        fail(f"the draft in Drafts offline: {drafts}")
    phone.evaluate(f"""(() => {{ const m = {vm('MailInbox')}; const row = (m.threads || []).find((t) => t.subject === 'MD4-4 reopened draft {T}');
        const el = [...document.querySelectorAll('.m-inbox .q-item')].find((r) => r.innerText.includes('MD4-4 reopened draft {T}')); if (el) el.click(); return !!el; }})()""")
    phone.wait("Compose with the draft", f"(() => {{ const c = {compose_vm()}; return c && c.state === 'ready' && c.draft.subject === 'MD4-4 reopened draft {T}'; }})()", 30)
    reopened = compose_fill("", f"MD4-4 reopened draft {T}, changed offline", "Changed offline and sent.")
    keep("md4-4-offline", f"reopened from Drafts offline, changed, sent: {reopened}; the outbox {outbox_summary()}")
    network(True)
    phone.wait("the outbox sent", lambda: (lambda ops: True if not [o for o in ops if o["state"] not in ("failed", "conflict", "held")] else None)(outbox_summary()), 180)
    time.sleep(3)
    sent = [m for m in server_mail("sent") if m["subject"].startswith(f"MD4-4 reopened draft {T}")]
    drafts = [m for m in server_mail("drafts") if m["subject"].startswith(f"MD4-4 reopened draft {T}")]
    left = outbox_summary()
    if len(sent) == 1 and not drafts and not left:
        passed("md4-4", f"queued offline; online one message in Sent {sent}, none in Drafts")
    else:
        differs("md4-4", f"Sent {sent}, Drafts {drafts}, the outbox {left}")


def md4_5():
    """MD4-5: offline, a chat message and a mail with a file queued, each discarded from its row; online nothing is
    sent, and the mail's file leaves the store's files."""
    context()
    ids = state["rooms"]
    files_before = adb("shell", "run-as", APP, "find", "client", "-type", "f", check=False).split()
    if network(False) != "none":
        fail("offline: Android still has a default network")
    open_room("MD6 Plain")
    compose_text(f"MD4-5 to be discarded {T}")
    compose(PEER_MAIL, f"MD4-5 discarded mail {T}", "Discarded offline.", file_bytes=200 * 1024)
    files_queued = adb("shell", "run-as", APP, "find", "client", "-type", "f", check=False).split()
    new_files = sorted(set(files_queued) - set(files_before))
    open_room("MD6 Plain")
    row = phone.wait("the chat message's Delete (after 20 s waiting)", """(() => { const p = [...document.querySelectorAll('.m-chat-pending')].find((x) => x.innerText.includes('MD4-5 to be discarded {T}'));
        const b = p && [...p.querySelectorAll('button')].find((x) => /Delete|Discard/.test(x.innerText)); return b ? b.innerText.trim() : null; })()""".replace("{T}", T), 60)
    phone.evaluate("""(() => { const p = [...document.querySelectorAll('.m-chat-pending')].find((x) => x.innerText.includes('MD4-5 to be discarded {T}'));
        [...p.querySelectorAll('button')].find((x) => /Delete|Discard/.test(x.innerText)).click(); return true; })()""".replace("{T}", T))
    time.sleep(1)
    dialog = phone.evaluate("(() => { const d = document.querySelector('.q-dialog'); return d ? d.innerText : null; })()")
    if dialog:
        phone.evaluate("(() => { const b = [...document.querySelectorAll('.q-dialog button')].find((x) => /Delete|Discard/.test(x.innerText)); if (b) b.click(); return !!b; })()")
        time.sleep(1)
    keep("md4-5-chat-discarded", f"the chat message's row: {row}, asked {dialog!r}; pending rows {pending_rows()}")
    shell_go("/qapps/Comms/Inbox/Mail")
    phone.wait("the Inbox's outbox lists the mail", "(document.querySelector('.m-inbox-outbox') || {}).innerText && document.querySelector('.m-inbox-outbox').innerText.includes('MD4-5 discarded mail {T}')".replace("{T}", T), 30)
    phone.evaluate("""(() => { const item = [...document.querySelectorAll('.m-inbox-outbox-item')].find((x) => x.innerText.includes('MD4-5 discarded mail {T}'));
        [...item.querySelectorAll('button')].find((x) => x.innerText.includes('Discard')).click(); return true; })()""".replace("{T}", T))
    time.sleep(1)
    asked = phone.evaluate("(() => { const d = document.querySelector('.q-dialog'); return d ? d.innerText : null; })()")
    phone.evaluate("(() => { const b = [...document.querySelectorAll('.q-dialog button')].find((x) => x.innerText.includes('Discard')); if (b) b.click(); return !!b; })()")
    time.sleep(2)
    left = outbox_summary()
    files_after = adb("shell", "run-as", APP, "find", "client", "-type", "f", check=False).split()
    kept_new = sorted(set(new_files) & set(files_after))
    keep("md4-5-mail-discarded", f"the mail discarded, asked {asked!r}; the outbox {left}; the files the queue added {new_files}, still there {kept_new}")
    network(True)
    time.sleep(15)
    phone.wait("the outbox emptied of the rest (the reads)", lambda: (lambda ops: True if not ops else None)(outbox_summary()), 180)
    left = outbox_summary()
    plain = server_messages(ids["MD6 Plain"])
    sent = [m for m in server_mail("sent") if m["subject"] == f"MD4-5 discarded mail {T}"]
    problems = []
    if count_text(plain, f"MD4-5 to be discarded {T}"):
        problems.append("the discarded chat message was sent")
    if sent:
        problems.append("the discarded mail was sent")
    if left:
        problems.append(f"the outbox still has {left}")
    if kept_new:
        problems.append(f"the mail's files are still in the store: {kept_new}")
    if not new_files:
        problems.append("no file of the mail was seen in the store while queued")
    if problems:
        differs("md4-5", "; ".join(problems))
    else:
        passed("md4-5", f"offline, both discarded from their rows (asked first: {asked!r}); online nothing sent; the mail's files {new_files} gone")


def md4_8():
    """MD4-8 (with md4-2's offline restart, which read the sealed room offline): in a server page an encrypted room
    offers Open in Chat, which shows it in the shell's Chat; My devices lists one device for this phone."""
    context()
    ids = state["rooms"]
    shell_go("/qapps/Comms/Settings/Devices")
    phone.wait("My devices", "document.body.innerText.includes('MR Moqui')", 30)
    devices = phone.evaluate("document.body.innerText")
    phone_rows = len(re.findall(r"MR Moqui on [^\n]*This browser", devices))
    names = re.findall(r"MR Moqui (?:on|desktop on) [^\n]*", devices)
    keep("md4-8-my-devices", f"My devices: {names}")
    opened = phone.evaluate(f"moquiDesktop.openRemote('/qapps/Comms/Chat?chatRoomId={ids['MD6 Sealed']}').then(() => 'ok', (e) => 'error: ' + String(e && (e.message || e)))")
    time.sleep(3)
    phone.connect()
    phone.wait("the server page's encrypted room says Open in Chat", "!!document.querySelector('.m-chat-crypto-elsewhere')", 60)
    said = phone.evaluate("document.querySelector('.m-chat-crypto-elsewhere').innerText.replace(/\\s+/g, ' ').trim()")
    keep("md4-8-server-page", f"openRemote {opened}; the server page's room says {said!r}")
    phone.evaluate("(() => { const b = document.querySelector('.m-chat-crypto-elsewhere button'); b.click(); return true; })()")
    time.sleep(3)
    phone.connect()
    shown = phone.wait("the room in the shell's Chat", "location.origin === 'http://moqui-shell.localhost' && document.body.innerText.includes('Sealed from the peer') && !!document.querySelector('.m-chat-composer') ? location.href : null", 60)
    keep("md4-8-open-in-chat", f"Open in Chat showed the shell at {shown}")
    if "Encrypted messages open in Chat" in said and phone_rows == 1:
        passed("md4-8", f"the server page's encrypted room: {said!r}; Open in Chat showed it in the shell's Chat, decrypted; My devices lists {names}")
    else:
        differs("md4-8", f"the server page said {said!r}; My devices {names}")


def room_vm_items():
    return phone.evaluate(f"""(() => {{ const r = {vm('ChatRoom')}; return r ? (r.items || []).filter((i) => i.eventSeq).map((i) => ({{ seq: i.eventSeq, mine: !!i.mine,
        text: (i.event && (i.event.bodyText || '')) || '' }})) : null; }})()""") or []


def room_act(seq, action, value):
    """A message's edit (value: the new HTML) or reaction (value: the key), as its menu and the reaction picker do."""
    return phone.evaluate(f"""(() => {{ const r = {vm('ChatRoom')}; const item = (r.items || []).find((i) => i.eventSeq === {int(seq)});
        if (!item) return 'no message ' + {int(seq)};
        return Promise.resolve(r.{'saveEdit' if action == 'edit' else 'react'}(item, {json.dumps(value)})).then(() => 'ok', (e) => 'error: ' + String(e && (e.message || e))); }})()""")


def server_log_since(mark):
    with open(SERVER_LOG, errors="replace") as log:
        log.seek(mark)
        return log.read()


def server_log_mark():
    try:
        return os.path.getsize(SERVER_LOG)
    except OSError:
        return 0


def md5_1():
    """MD5-1: with the relay dropping the answers, a chat message, an edit and a reaction of the phone's own messages,
    a thread archived and a mail with a file; then the answers let through: each made once, the retries answered
    duplicate. A poll's vote is not tried (no poll in the fixture)."""
    context()
    ids = state["rooms"]
    if "MD6 thread one" in [m["subject"] for m in server_mail("archive")]:
        mail_view("archive")
        thread_action("MD6 thread one", "unarchive")
    open_room("MD6 Plain")
    compose_text(f"MD5-1 to be edited {T}")
    phone.wait("the message to edit sent", lambda: next((i for i in room_vm_items() if i["mine"] and f"MD5-1 to be edited {T}" in i["text"]), None), 60)
    mark = server_log_mark()
    relay("drop-posts")
    say("the relay drops the answers of POSTs")
    seen = {}
    target = next(i for i in room_vm_items() if i["mine"] and f"MD5-1 to be edited {T}" in i["text"])
    compose_text(f"MD5-1 lost answer {T}")
    seen["edit"] = room_act(target["seq"], "edit", f"<p>MD5-1 edited {T}</p>")
    seen["react"] = room_act(target["seq"], "react", "👍")
    time.sleep(2)
    seen["room_waiting"] = {"pending": pending_rows(), "changes": phone.evaluate("[...document.querySelectorAll('.m-chat-change')].map((c) => c.dataset.change + ':' + c.dataset.pending + ':' + c.innerText.trim())")}
    keep("md5-1-chat-waiting", f"answers dropped: {json.dumps(seen)}")
    seen["mail_send"] = compose(PEER_MAIL, f"MD5-1 lost answer mail {T}", "Its answer was lost.", file_bytes=150 * 1024)
    shell_go("/qapps/Comms/Inbox/Mail")
    phone.wait("the Inbox", "document.body.innerText.includes('MD6 thread one')", 60)
    thread_action("MD6 thread one", "archive")
    time.sleep(3)
    seen["outbox_card"] = inbox_outbox_text()
    seen["outbox"] = outbox_summary()
    keep("md5-1-waiting", f"answers dropped: the Inbox's outbox {seen['outbox_card']!r}; the outbox {seen['outbox']}")
    time.sleep(20)
    relay("pass")
    say("the relay lets the answers through")
    phone.wait("the outbox sent", lambda: (lambda ops: True if not ops else None)(outbox_summary()), 300)
    time.sleep(3)
    plain = server_messages(ids["MD6 Plain"])
    edited = [m for m in plain if m["seq"] == target["seq"]]
    log = server_log_since(mark)
    seen["online"] = {"lost_answer_count": count_text(plain, f"MD5-1 lost answer {T}"), "edited": edited,
                      "sent": mail_files(f"MD5-1 lost answer mail {T}"), "inbox": [m["subject"] for m in server_mail("inbox")],
                      "duplicate_lines": len(re.findall(r"duplicate", log, re.I))}
    keep("md5-1-made-once", f"the answers through: {json.dumps(seen['online'])}")
    problems = []
    if seen["online"]["lost_answer_count"] != 1:
        problems.append(f"the message is in the room {seen['online']['lost_answer_count']} times")
    if not edited or f"MD5-1 edited {T}" not in edited[0]["text"]:
        problems.append(f"the edit is not made: {edited}")
    elif edited[0]["reactions"] not in (["👍:1"],):
        problems.append(f"the reaction is not made once: {edited[0]['reactions']}")
    if seen["online"]["sent"] != [[[f"md6-{150 * 1024}.bin", 150 * 1024]]]:
        problems.append(f"the mail in Sent with its file once: {seen['online']['sent']}")
    if "MD6 thread one" in seen["online"]["inbox"]:
        problems.append("the thread is not archived")
    if problems:
        differs("md5-1", "; ".join(problems) + f" (seen {json.dumps(seen)[:1200]})")
    else:
        passed("md5-1", f"with the answers dropped each waited (the room's row and change, the Inbox's outbox) and was tried again; once through, each made once: one message, one edit, one reaction, the thread archived, one mail in Sent with its file once; the server's log has {seen['online']['duplicate_lines']} 'duplicate' lines")


def md5_5():
    """MD5-5: offline, a message to a room this user is then taken out of (by md6.peer), a message to another room and a
    reaction there; online the first says Not sent with the server's reason, with Retry and Discard (Delete); the
    others are made without waiting for it; Discard drops it and nothing more is sent."""
    context()
    ids = state["rooms"]
    open_room("MD6 Plain")
    peer_seq = max(i["seq"] for i in room_vm_items() if not i["mine"])
    if network(False) != "none":
        fail("offline: Android still has a default network")
    open_room("MD6 Second")
    compose_text(f"MD5-5 to a room I leave {T}")
    open_room("MD6 Plain")
    compose_text(f"MD5-5 to another room {T}")
    seen = {"react": room_act(peer_seq, "react", "🎉")}
    removed = browser.evaluate(f"""moqui.request('/apps/BasicComms/Chat/removeMember', {{ method: 'POST', params: {{ chatRoomId: {json.dumps(ids['MD6 Second'])},
        userId: {json.dumps(state['phone_user'])} }} }}).then((r) => r.status, (e) => 'error ' + (e.status || e))""")
    keep("md5-5-queued", f"offline: a message to MD6 Second, one to MD6 Plain and a reaction there; md6.peer took md6.droid out of MD6 Second: {removed}; the outbox {outbox_summary()}")
    network(True)
    open_room("MD6 Plain")
    phone.wait("the other room's message and the reaction made", lambda: (lambda msgs: True if count_text(msgs, f"MD5-5 to another room {T}") == 1 and any("🎉" in r for m in msgs if m["seq"] == peer_seq for r in m["reactions"]) else None)(server_messages(ids["MD6 Plain"])), 180)
    ops = outbox_summary()
    failed = [o for o in ops if o["kind"] == "chat-send" and o["state"] == "failed"]
    open_room("MD6 Second", ids["MD6 Second"])
    row = phone.wait("the refused message's row", f"""(() => {{ const p = [...document.querySelectorAll('.m-chat-pending')].find((x) => x.innerText.includes('MD5-5 to a room I leave {T}'));
        return p ? {{ status: p.dataset.pending, text: p.innerText.replace(/\\s+/g, ' ').trim() }} : null; }})()""", 60)
    keep("md5-5-refused", f"online: the other room's message and the reaction made; the refused one's row {row}; the outbox {ops}")
    phone.evaluate(f"""(() => {{ const p = [...document.querySelectorAll('.m-chat-pending')].find((x) => x.innerText.includes('MD5-5 to a room I leave {T}'));
        const b = p && [...p.querySelectorAll('button')].find((x) => /Delete|Discard/.test(x.innerText)); if (b) b.click(); return !!b; }})()""")
    time.sleep(1)
    phone.evaluate("(() => { const b = [...document.querySelectorAll('.q-dialog button')].find((x) => /Delete|Discard/.test(x.innerText)); if (b) b.click(); return !!b; })()")
    time.sleep(3)
    left = outbox_summary()
    keep("md5-5-discarded", f"Delete on the refused row; the outbox {left}")
    browser.evaluate(f"""moqui.request('/apps/BasicComms/Chat/addMembers', {{ method: 'POST', params: {{ chatRoomId: {json.dumps(ids['MD6 Second'])},
        userIds: {json.dumps(state['phone_user'])} }} }}).then((r) => r.status, (e) => 'error ' + (e.status || e))""")
    problems = []
    if not row or row["status"] != "failed" or "Retry" not in row["text"]:
        problems.append(f"the refused message's row: {row}")
    if left:
        problems.append(f"the outbox after Delete: {left}")
    if problems:
        differs("md5-5", "; ".join(problems))
    else:
        passed("md5-5", f"the refused message: {row['text']!r}; the other room's message and the reaction made meanwhile; Delete dropped it")


class AsUser:
    """A user in a browser of this machine (md6.droid with a password and a code by default), for a change made
    elsewhere."""

    def __init__(self, code, username=PHONE_USER, base=None):
        import http.cookiejar
        self.base = base or HOST1
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
        self.token = None
        login = {"username": username, "password": PASSWORD}
        if code:
            login["code"] = code
        status, answer = self.request("POST", "/rest/login", body=login)
        if status >= 400:
            fail(f"{username}'s sign-in in a browser: {status} {answer}")

    def request(self, method, path, body=None, form=None):
        import urllib.error
        import urllib.parse
        request = urllib.request.Request(self.base + path, method=method)
        request.add_header("Accept", "application/json")
        request.add_header("X-Requested-With", "XMLHttpRequest")
        data = None
        if body is not None:
            data = json.dumps(body).encode()
            request.add_header("Content-Type", "application/json")
        elif form is not None:
            fields = dict(form)
            if self.token:
                fields["moquiSessionToken"] = self.token
            data = urllib.parse.urlencode(fields).encode()
            request.add_header("Content-Type", "application/x-www-form-urlencoded")
        if self.token and method != "GET":
            request.add_header("X-CSRF-Token", self.token)
        try:
            response = self.opener.open(request, data=data, timeout=30)
            status, text, headers = response.status, response.read().decode(), response.headers
        except urllib.error.HTTPError as err:
            status, text, headers = err.code, err.read().decode(), err.headers
        self.token = headers.get("X-CSRF-Token") or self.token
        try:
            return status, json.loads(text) if text.strip() else {}
        except ValueError:
            return status, {"text": text[:300]}


def md5_6():
    """MD5-6: a draft saved online; offline changed here and sent; meanwhile changed and saved in a browser. Online:
    nothing sent, the Outbox says it changed elsewhere and keeps this phone's version as a copy; the browser's draft
    stays; Retry sends this phone's version once and the copy goes."""
    context()
    subject = f"MD5-6 conflict {T}"
    compose(PEER_MAIL, subject, "Saved online.", send=False)
    from_value = phone.evaluate(f"(() => {{ const c = {compose_vm()}; return c.draft.fromValue; }})()")
    phone.evaluate(f"(() => {{ const c = {compose_vm()}; return c.save(true).then(() => c.close()).then(() => true); }})()")
    time.sleep(2)
    draft = phone.wait("the draft in Drafts online", lambda: next((d for d in mail_view("drafts") if d["subject"] == subject), None), 60)
    draft_id = draft["key"].split(":", 1)[1]
    if network(False) != "none":
        fail("offline: Android still has a default network")
    mail_view("drafts")
    phone.evaluate(f"""(() => {{ const el = [...document.querySelectorAll('.m-inbox .q-item')].find((r) => r.innerText.includes({json.dumps(subject)})); if (el) el.click(); return !!el; }})()""")
    phone.wait("Compose with the draft offline", f"(() => {{ const c = {compose_vm()}; return c && c.state === 'ready' && c.draft.subject === {json.dumps(subject)}; }})()", 30)
    sent = compose_fill("", subject + " (phone)", "The phone's version, sent offline.")
    keep("md5-6-offline-send", f"the draft {draft_id} reopened offline, changed and sent: {sent}; the outbox {outbox_summary()}")
    elsewhere = AsUser(next_code())
    status, answer = elsewhere.request("POST", "/apps/BasicComms/Inbox/Compose/saveDraft", form={"emailMessageId": draft_id,
        "fromValue": from_value, "toJson": json.dumps([{"value": PEER_MAIL, "label": PEER_MAIL}]), "subject": subject + " (browser)",
        "body": "<p>The browser's version.</p>"})
    keep("md5-6-browser-save", f"the same draft saved in a browser: {status} {json.dumps(answer)[:300]}")
    network(True)
    conflict = phone.wait("the send's conflict", lambda: next((o for o in outbox_summary() if o["state"] == "conflict"), None), 180)
    shell_go("/qapps/Comms/Inbox/Mail")
    time.sleep(2)
    card = inbox_outbox_text()
    sent_now = [m for m in server_mail("sent") if m["subject"].startswith(subject)]
    drafts_now = [m["subject"] for m in server_mail("drafts") if m["subject"].startswith(subject)]
    keep("md5-6-conflict", f"online: the outbox {conflict}; the Inbox's outbox {card!r}; Sent {sent_now}; Drafts {drafts_now}")
    phone.evaluate("""(() => { const item = [...document.querySelectorAll('.m-inbox-outbox-item')].find((x) => x.querySelector('.m-inbox-open-copy'));
        if (item) item.querySelector('.m-inbox-open-copy').click(); return !!item; })()""")
    copy = phone.wait("the copy opened in Compose", f"(() => {{ const c = {compose_vm()}; return c && c.state === 'ready' ? {{ subject: c.draft.subject, body: c.draft.body }} : null; }})()", 30)
    keep("md5-6-copy", f"Open the copy: {copy}")
    phone.evaluate(f"(() => {{ const c = {compose_vm()}; c.close(); return true; }})()")
    shell_go("/qapps/Comms/Inbox/Mail")
    time.sleep(2)
    phone.evaluate("""(() => { const item = [...document.querySelectorAll('.m-inbox-outbox-item')].find((x) => x.dataset.outbox === 'conflict');
        const b = item && [...item.querySelectorAll('button')].find((x) => x.innerText.includes('Retry')); if (b) b.click(); return !!b; })()""")
    phone.wait("the outbox sent after Retry", lambda: (lambda ops: True if not ops else None)(outbox_summary()), 120)
    time.sleep(3)
    sent_after = [m["subject"] for m in server_mail("sent") if m["subject"].startswith(subject)]
    drafts_after = [m["subject"] for m in server_mail("drafts") if m["subject"].startswith(subject)]
    keep("md5-6-retry", f"Retry: Sent {sent_after}; Drafts {drafts_after}; the Inbox's outbox {inbox_outbox_text()!r}")
    problems = []
    if sent_now:
        problems.append(f"something was sent before Retry: {sent_now}")
    if "Changed elsewhere" not in card:
        problems.append(f"the Inbox's outbox did not say it changed elsewhere: {card!r}")
    if not copy or "(phone)" not in copy["subject"]:
        problems.append(f"the copy is not this phone's version: {copy}")
    if sent_after != [subject + " (phone)"]:
        problems.append(f"after Retry Sent has {sent_after}")
    if problems:
        differs("md5-6", "; ".join(problems))
    else:
        passed("md5-6", f"online the send conflicted: {card.strip()[:160]!r}; the copy has the phone's version; the browser's draft {drafts_now}; Retry sent the phone's version once; Drafts after {drafts_after}")


def kill_app():
    pid = app_pid()
    if pid:
        adb("shell", "run-as", APP, "kill", "-9", pid, check=False)
    deadline = time.time() + 10
    while time.time() < deadline and app_pid() == pid and pid:
        time.sleep(0.3)
    return pid


def md6_5():
    """MD6-5: offline, a chat message, a reaction and a mail with a file over 1 MB queued; online, the process ended
    (kill -9) while they send (the relay holding the answers of the POSTs); opened again: each sent once. Then one
    queued offline, the app swiped away, the network back without opening it: WorkManager's background send sends it."""
    context()
    ids = state["rooms"]
    open_room("MD6 Plain")
    peer_seq = max(i["seq"] for i in room_vm_items() if not i["mine"])
    if network(False) != "none":
        fail("offline: Android still has a default network")
    compose_text(f"MD6-5 queued before the kill {T}")
    seen = {"react": room_act(peer_seq, "react", "🚀")}
    seen["mail"] = compose(PEER_MAIL, f"MD6-5 mail before the kill {T}", "A file over 1 MB.", file_bytes=1200 * 1024)
    seen["queued"] = outbox_summary()
    keep("md6-5-queued", f"offline: queued {seen['queued']}")
    relay("drop-posts")
    adb("shell", "cmd", "connectivity", "airplane-mode", "disable", check=False)
    adb("shell", "svc", "wifi", "enable", check=False)
    adb("shell", "svc", "data", "enable", check=False)
    phone.wait("a send under way", lambda: next((o for o in outbox_summary() if o["state"] == "sending"), None), 120)
    time.sleep(3)
    seen["sending"] = outbox_summary()
    killed = kill_app()
    keep("md6-5-killed", f"online with the POSTs' answers held, the process {killed} killed (kill -9) while {seen['sending']}")
    relay("pass")
    start_app()
    phone.wait("the shell after the kill", "!!(window.moquiDesktop && moqui.webrootVue)", 60)
    phone.wait("the outbox sent after the start", lambda: (lambda ops: True if not ops else None)(outbox_summary()), 240)
    time.sleep(3)
    plain = server_messages(ids["MD6 Plain"])
    seen["after"] = {"message": count_text(plain, f"MD6-5 queued before the kill {T}"),
                     "reaction": [r for m in plain if m["seq"] == peer_seq for r in m["reactions"] if "🚀" in r],
                     "mail": mail_files(f"MD6-5 mail before the kill {T}")}
    keep("md6-5-after-start", f"opened again: {json.dumps(seen['after'])}")
    # the background send, the app closed
    open_room("MD6 Plain")
    if network(False) != "none":
        fail("offline: Android still has a default network")
    compose_text(f"MD6-5 sent in the background {T}")
    time.sleep(1)
    gone = swipe_away()
    adb("logcat", "-c", check=False)
    network(True)
    sent_bg = None
    deadline = time.time() + 300
    while time.time() < deadline:
        if count_text(server_messages(ids["MD6 Plain"]), f"MD6-5 sent in the background {T}"):
            sent_bg = time.time()
            break
        time.sleep(5)
    log = adb("logcat", "-d", check=False)
    ran = [line for line in log.splitlines() if "Outbox: a background send ran" in line]
    front = foreground_app()
    keep("md6-5-background-send", f"swiped away (ended: {gone}); network back, the app not opened (in front: {front!r}); sent: {bool(sent_bg)}; log: {ran[:3]}")
    count_bg = count_text(server_messages(ids["MD6 Plain"]), f"MD6-5 sent in the background {T}")
    start_app()
    problems = []
    if seen["after"]["message"] != 1 or len(seen["after"]["reaction"]) != 1:
        problems.append(f"after the kill: the message {seen['after']['message']} times, the reaction {seen['after']['reaction']}")
    if seen["after"]["mail"] != [[[f"md6-{1200 * 1024}.bin", 1200 * 1024]]]:
        problems.append(f"after the kill: the mail's files {seen['after']['mail']}")
    if count_bg != 1 or not ran or front == APP:
        problems.append(f"the background send: sent {count_bg} times, log lines {len(ran)}, in front {front!r}")
    if problems:
        differs("md6-5", "; ".join(problems))
    else:
        passed("md6-5", f"killed mid-send ({seen['sending']}): opened again each was made once (message, reaction, mail with its 1.2 MB file); a message queued offline went with the app swiped away and not opened: {ran[0].split('moqui-mobile: ')[-1] if ran else ''}")


def shell_state():
    return phone.evaluate("moquiDesktop.state().then((s) => ({ current: s.current, accounts: (s.accounts || []).map((a) => ({ id: a.id, server: a.server, signedIn: a.signedIn !== false })) }))")


def switch_to(account_id):
    """The shell's account switch (a server page shows the shell first: its button back to the app, as the account
    menu is the shell's; one webview on Android)."""
    to_shell()
    phone.evaluate(f"moquiDesktop.switchAccount({json.dumps(account_id)}).then(() => true, (e) => 'error: ' + String(e && (e.message || e)))")
    time.sleep(3)
    phone.connect()
    phone.wait("the shell of the account switched to", f"location.origin === 'http://moqui-shell.localhost' && !!(window.moqui && moqui.webrootVue) && moquiDesktop.state().then((s) => s.current === {json.dumps(account_id)})", 60)


def md6_6():
    """MD6-6: a second account on the second server; switched each way with a server page open: each its own chat and
    mail, the server page closed at a switch, a chat draft in one not in the other."""
    context()
    adb("reverse", f"tcp:{opts.server2}", f"tcp:{opts.server2}")
    # md6.peer on the second server, to send a message only it has
    peer2 = AsUser(None, PEER_USER, f"http://127.0.0.1:{opts.server2}")
    before = shell_state()
    first = next(a["id"] for a in before["accounts"] if a["server"] == SERVER1)
    if before["current"] != first:
        switch_to(first)
    open_room("MD6 Plain")
    compose_text(f"Draft of account one {T}", send=False)
    time.sleep(1.5)
    shell_go("/qapps/Comms/Inbox/Mail")
    known = next((a["id"] for a in before["accounts"] if a["server"] == SERVER2), None)
    if known:
        switch_to(known)
        keep("md6-6-add-account", f"accounts {before}: the second server's account is there from an earlier run")
    else:
        phone.evaluate("moquiDesktop.addAccount().then(() => true, (e) => 'error: ' + String(e && (e.message || e)))")
        time.sleep(2)
        phone.connect()
        phone.wait("the sign-in for another account", "!!document.querySelector('.m-shell-sign-in')", 30)
        keep("md6-6-add-account", f"accounts {before}; Add account shows the sign-in")
        sign_in_api(SERVER2, server=2)
    after = shell_state()
    second = after["current"]
    rooms2 = room_ids()
    status, answer = peer2.request("POST", "/apps/BasicComms/Chat/send", form={"chatRoomId": rooms2["MD6 Plain"], "body": f"<p>Only on server two {T}</p>",
                                                                              "clientRef": f"c2{T}"})
    if status >= 400:
        fail(f"md6.peer's message on the second server: {status} {answer}")
    open_room("MD6 Plain")
    phone.wait("the second server's message in its MD6 Plain", f"document.body.innerText.includes('Only on server two {T}')", 60)
    draft2 = phone.evaluate("(document.querySelector('.m-chat-composer [contenteditable]') || {}).innerText || ''")
    keep("md6-6-second-account", f"signed in on {SERVER2}: accounts {after}; its MD6 Plain has its own message; its composer {draft2!r}")
    opened = phone.evaluate("moquiDesktop.openRemote('/qapps/Comms/Inbox/Mail').then(() => 'ok', (e) => 'error: ' + String(e && (e.message || e)))")
    time.sleep(3)
    phone.connect()
    page = phone.evaluate("location.origin + location.pathname")
    keep("md6-6-server-page", f"a server page of the second account open: {opened} {page}")
    switch_to(first)
    origin_after_switch = phone.evaluate("location.origin")
    open_room("MD6 Plain")
    texts1 = " ".join(room_texts())
    draft1 = phone.evaluate("(document.querySelector('.m-chat-composer [contenteditable]') || {}).innerText || ''")
    keep("md6-6-switched-to-first", f"switched to {first}: the page is {origin_after_switch}; its MD6 Plain has the second's message: {('Only on server two ' + T) in texts1}; its composer {draft1!r}")
    switch_to(second)
    open_room("MD6 Plain")
    texts2 = " ".join(room_texts())
    draft2_again = phone.evaluate("(document.querySelector('.m-chat-composer [contenteditable]') || {}).innerText || ''")
    keep("md6-6-switched-to-second", f"switched to {second}: its MD6 Plain has its own message: {('Only on server two ' + T) in texts2}; its composer {draft2_again!r}")
    switch_to(first)
    problems = []
    if len(after["accounts"]) != 2 or first == second:
        problems.append(f"two accounts: {after}")
    if origin_after_switch != "http://moqui-shell.localhost":
        problems.append(f"the server page stayed after the switch: {origin_after_switch}")
    if ("Only on server two " + T) in texts1 or ("Only on server two " + T) not in texts2:
        problems.append("each account's chat is not its own")
    if f"Draft of account one {T}" not in draft1 or f"Draft of account one {T}" in draft2 or f"Draft of account one {T}" in draft2_again:
        problems.append(f"the draft: account one {draft1!r}, account two {draft2!r} / {draft2_again!r}")
    if problems:
        differs("md6-6", "; ".join(problems))
    else:
        passed("md6-6", f"accounts {[a['id'] for a in after['accounts']]} on two servers: each its own rooms and messages; the server page closed at the switch; account one's chat draft only in account one")


def push_json():
    raw = adb("shell", "run-as", APP, "cat", "client/push.json", check=False)
    try:
        return json.loads(raw)
    except ValueError:
        return {"__raw": raw[:300]}


def md6_11():
    """MD6-11: offline, a chat message queued; this phone revoked from BOSS's Apps and devices in a browser; online:
    nothing sent with the old key, the shell asks to sign in, the push registration gone. Signed in again, the message
    is sent once."""
    context()
    ids = state["rooms"]
    current = shell_state()
    first = next(a["id"] for a in current["accounts"] if a["server"] == SERVER1)
    if current["current"] != first:
        switch_to(first)
    pushed_before = push_json()
    open_room("MD6 Plain")
    if network(False) != "none":
        fail("offline: Android still has a default network")
    compose_text(f"MD6-11 queued before the revocation {T}")
    time.sleep(1)
    browser_user = AsUser(next_code())
    status, devices = browser_user.request("GET", "/qapps/clientDevices")
    phones = sorted([d for d in (devices or {}).get("deviceList") or [] if "MR Moqui on" in str(d.get("deviceName"))], key=lambda d: int(d.get("lastUsedDate") or 0))
    if status >= 400 or not phones:
        fail(f"the browser's list of md6.droid's devices: {status} {devices}")
    status, answer = browser_user.request("POST", "/qapps/revokeClientDevice", form={"loginKey": phones[-1]["loginKey"]})
    if status >= 400 or not (answer or {}).get("revoked"):
        fail(f"the browser revokes the phone: {status} {answer}")
    keep("md6-11-revoked", f"offline, a message queued ({outbox_summary()}); the browser revoked {phones[-1].get('deviceName')!r} (last used {phones[-1].get('lastUsedDate')}): {answer}")
    mark = server_log_mark()
    network(True)
    asked = phone.wait("the shell asking to sign in again", lambda: (lambda s: s if s and not next((a for a in s["accounts"] if a["id"] == first), {}).get("signedIn", True) else None)(
        phone.evaluate("moquiDesktop.state ? moquiDesktop.state().then((s) => ({ current: s.current, accounts: (s.accounts || []).map((a) => ({ id: a.id, signedIn: a.signedIn !== false })) })) : null")), 120)
    time.sleep(5)
    plain = server_messages(ids["MD6 Plain"])
    sent_with_old = count_text(plain, f"MD6-11 queued before the revocation {T}")
    pushed_after = push_json()
    shown = phone.evaluate("document.body.innerText.slice(0, 300)")
    ops = outbox_summary() if phone.evaluate("!!(window.moquiDesktop && moquiDesktop.outbox)") else None
    keep("md6-6-sign-in-asked" if False else "md6-11-sign-in-asked", f"online: accounts {asked}; the message on the server {sent_with_old} times; the outbox {ops}; push.json registered {pushed_after.get('registered')}, before {pushed_before.get('registered')}; the shell shows {shown!r}")
    problems = []
    if sent_with_old:
        problems.append("the queued message was sent with the revoked key")
    if first in (pushed_after.get("registered") or {}):
        problems.append(f"the push registration is still kept: {pushed_after.get('registered')}")
    if problems:
        differs("md6-11", "; ".join(problems))
    else:
        passed("md6-11", f"revoked while offline with a message queued: online nothing was sent, the shell signed the account out and asks to sign in ({asked}); the push registration gone from push.json ({pushed_before.get('registered')} -> {pushed_after.get('registered')})")


def version_code():
    found = re.search(r"versionCode=(\d+)", adb("shell", "dumpsys", "package", APP, check=False))
    return int(found.group(1)) if found else None


def md6_12():
    """MD6-12 (--upgrade-apk, a build with a higher version code): signed in, data read and a message queued offline;
    the newer APK installed over it (`adb install -r`), opened offline: still signed in (the Keystore-sealed key
    read), the store's data there, the message still queued; online it is sent once; the push registration kept."""
    if not opts.upgrade_apk:
        fail("md6-12 needs --upgrade-apk")
    context()
    ids = state["rooms"]
    before = {"version": version_code(), "push": push_json().get("registered"), "state": shell_state()}
    open_room("MD6 Plain")
    texts_before = room_texts()
    if network(False) != "none":
        fail("offline: Android still has a default network")
    compose_text(f"MD6-12 queued before the upgrade {T}")
    time.sleep(1)
    before["outbox"] = outbox_summary()
    keep("md6-12-before", f"before the upgrade: {json.dumps(before)}")
    installed = subprocess.run([opts.adb, "-s", opts.serial, "install", "-r", opts.upgrade_apk], capture_output=True, text=True, timeout=300)
    after = {"install": (installed.stdout + installed.stderr).strip()[-200:], "version": version_code()}
    start_app()
    phone.wait("the shell after the upgrade", "!!(window.moquiDesktop && moqui.webrootVue)", 60)
    after["state"] = shell_state()
    after["outbox"] = outbox_summary()
    open_room("MD6 Plain")
    after["texts_kept"] = sum(1 for t in texts_before if t in room_texts())
    keep("md6-12-after-offline", f"after the upgrade, offline: {json.dumps(after)} of {len(texts_before)} messages")
    network(True)
    phone.wait("the queued message sent", lambda: count_text(server_messages(ids["MD6 Plain"]), f"MD6-12 queued before the upgrade {T}") or None, 180)
    time.sleep(5)
    after["sent"] = count_text(server_messages(ids["MD6 Plain"]), f"MD6-12 queued before the upgrade {T}")
    after["push"] = push_json().get("registered")
    keep("md6-12-after-online", f"online: sent {after['sent']} times; push registrations {after['push']}")
    problems = []
    if after["version"] <= (before["version"] or 0):
        problems.append(f"the version code did not go up: {before['version']} -> {after['version']}")
    signed = next((a for a in after["state"]["accounts"] if a["server"] == SERVER1), {})
    if not signed.get("signedIn"):
        problems.append(f"not signed in after the upgrade: {after['state']}")
    if after["texts_kept"] != len(texts_before):
        problems.append(f"{after['texts_kept']} of {len(texts_before)} messages shown offline")
    if after["sent"] != 1:
        problems.append(f"the queued message was sent {after['sent']} times")
    if after["push"] != before["push"]:
        problems.append(f"the push registrations changed: {before['push']} -> {after['push']}")
    if problems:
        differs("md6-12", "; ".join(problems))
    else:
        passed("md6-12", f"versionCode {before['version']} -> {after['version']} by adb install -r: still signed in, MD6 Plain's {len(texts_before)} messages there offline, the queued message sent once online, the push registrations kept {after['push']}")


PIN = "1111"


def locked():
    return "isKeyguardShowing=true" in adb("shell", "dumpsys", "window", check=False)


def focus_window():
    found = re.search(r"mCurrentFocus=Window\{[^ ]+ [^ ]+ ([^ }]+)", adb("shell", "dumpsys", "window", check=False))
    return found.group(1) if found else ""


def lock_phone():
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    time.sleep(1)
    adb("shell", "input", "keyevent", "KEYCODE_SLEEP")
    time.sleep(3)


def unlock_phone():
    adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
    time.sleep(1)
    adb("shell", "wm", "dismiss-keyguard", check=False)
    time.sleep(1.5)
    adb("shell", "input", "text", PIN)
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


def browser_call(video=False, e2ee=False):
    got = browser.evaluate(f"""moqui.call.startCall({{ calleeUserIdList: {json.dumps(state['phone_user'])}, video: {json.dumps(video)}, requireE2ee: {json.dumps(e2ee)} }})
        .then((s) => ({{ id: s.callSessionId, mode: s.call && s.call.encryptionMode, reason: s.reasonCode, errors: s.errors }}), (e) => ({{ error: String(e && (e.message || e)) }}))""")
    if not got or not got.get("id"):
        fail(f"md6.peer's call: {got}")
    return got


def browser_call_state(call_id):
    return browser.evaluate(f"""(() => {{ const c = moqui.call.state.calls[{json.dumps(call_id)}] || {{}}; return {{ phase: moqui.call.state.phase,
        current: moqui.call.state.current, status: c.statusId || c.status || null, legs: (c.legList || c.legs || []).map((l) => [l.userId, l.statusId || l.status]) }}; }})()""")


def call_stats(page):
    return page.evaluate("""(async () => { const pcs = [moqui.call.pc].filter(Boolean); const out = { phase: moqui.call.state.phase, in: {}, out: {},
        e2ee: !!(moqui.callKeys && moqui.callKeys.state && moqui.callKeys.state.active),
        mode: (moqui.call.state.calls[moqui.call.state.current] || {}).encryptionMode || null,
        noDecrypt: /frames do not decrypt/i.test(document.body.innerText) };
        for (const pc of pcs) { (await pc.getStats()).forEach((s) => {
            if (s.type === 'inbound-rtp') out.in[s.kind] = (out.in[s.kind] || 0) + (s.bytesReceived || 0);
            if (s.type === 'outbound-rtp') out.out[s.kind] = (out.out[s.kind] || 0) + (s.bytesSent || 0); }); }
        return out; })()""")


def flow(seconds=3):
    """Each side's bytes in and out over `seconds`."""
    a = {"phone": call_stats(phone), "browser": call_stats(browser)}
    time.sleep(seconds)
    b = {"phone": call_stats(phone), "browser": call_stats(browser)}
    return {side: {"phase": b[side]["phase"], "e2ee": b[side]["e2ee"], "mode": b[side]["mode"], "noDecrypt": b[side]["noDecrypt"],
                   "in": {k: v - a[side]["in"].get(k, 0) for k, v in b[side]["in"].items()},
                   "out": {k: v - a[side]["out"].get(k, 0) for k, v in b[side]["out"].items()}} for side in a}


def browser_to_calls():
    browser.evaluate("location.href = '/qapps/BasicComms/Calls'")
    time.sleep(3)
    browser.connect()
    browser.wait("the browser's call store", "!!(window.moqui && moqui.call && moqui.call.me)", 60)


def md6_7():
    """MD6-7: a PIN lock, the app in the background. A ring by DebugRingReceiver (the FCM handler, no server) shows over
    the lock screen. A real call from md6.peer's browser comes by UnifiedPush (ntfy.sh): its time to the ring, Answer over
    the lock screen in the call (audio's bytes each way), hang-up back to the lock screen. Decline with the app swiped
    away; the caller cancelling; a ring's end for an answer elsewhere (DebugRingReceiver's ringEnded); and in Doze. The lock
    is cleared at the end."""
    context()
    browser_to_calls()
    current = shell_state()
    first = next(a["id"] for a in current["accounts"] if a["server"] == SERVER1)
    if current["current"] != first:
        switch_to(first)
    push_id = push_json().get("registered", {}).get(first)
    if not push_id:
        fail(f"no push registration for {first}: {push_json()}")
    adb("shell", "locksettings", "clear", "--old", PIN, check=False)
    adb("shell", "locksettings", "set-pin", PIN)
    results_7 = {}
    try:
        # DebugRingReceiver: the FCM handler's ring, with no server
        lock_phone()
        adb("shell", "cmd", "deviceidle", "tempwhitelist", "-d", "60000", APP, check=False)
        adb("shell", "am", "broadcast", "-f", "32", "-n", f"{APP}/.DebugRingReceiver", "--es", "kind", "ring", "--es", "callSessionId", "999001",
            "--es", "pushId", push_id, "--es", "caller", "'Debug Caller'", "--es", "video", "false", "--el", "ringSeconds", "30")
        waited, nodes = ring_screen(15)
        results_7["debug_ring"] = {"seconds": waited, "locked": locked(), "caller": bool(node_with(nodes, "Debug Caller"))}
        keep("md6-7-debug-ring", f"DebugRingReceiver's ring on the locked phone: {results_7['debug_ring']}")
        adb("shell", "am", "broadcast", "-n", f"{APP}/.DebugRingReceiver", "--es", "kind", "ringEnded", "--es", "callSessionId", "999001", "--es", "reason", "canceled")
        results_7["debug_ring"]["ended_s"] = ring_gone(15)
        keep("md6-7-debug-ring-ended", f"DebugRingReceiver's ringEnded (canceled): the ring went in {results_7['debug_ring']['ended_s']} s")

        # a real call by UnifiedPush: the ring, Answer, the call over the lock screen, hang-up
        time.sleep(3)
        started = time.time()
        call = browser_call()
        waited, nodes = ring_screen(30)
        results_7["real_ring"] = {"seconds": waited, "locked": locked(), "call": call["id"]}
        keep("md6-7-real-ring", f"md6.peer's call {call}: the ring over the lock screen after {waited} s (locked {locked()})")
        if not waited:
            fail("the real call's ring did not show")
        tap(node_with(nodes, r"^Answer$", package=APP))
        phone.connect()
        phone.wait("the phone in the call", "moqui.call && moqui.call.state.phase === 'connected'", 60)
        browser.wait("the browser in the call", "moqui.call.state.phase === 'connected'", 30)
        results_7["answered"] = {"focus": focus_window(), "locked": locked(), "flow": flow()}
        keep("md6-7-answered", f"Answer: {json.dumps(results_7['answered'])}")
        phone.evaluate("moqui.call.leave().then(() => 'left')")
        left_at = time.time()
        back = None
        while time.time() - left_at < 30:
            if locked() and "org.moqui.mobile" not in focus_window():
                back = time.time() - left_at
                break
            time.sleep(0.5)
        results_7["hang_up"] = {"back_to_lock_s": back, "focus": focus_window(), "browser": browser_call_state(call["id"])}
        keep("md6-7-hung-up", f"the phone hung up: {json.dumps(results_7['hang_up'])}")

        # Decline with the app swiped away
        unlock_phone()
        start_app()
        time.sleep(2)
        swiped = swipe_away()
        lock_phone()
        call = browser_call()
        waited, nodes = ring_screen(30)
        results_7["decline"] = {"swiped": swiped, "ring_s": waited}
        if waited:
            tap(node_with(nodes, r"^Decline$", package=APP))
            time.sleep(4)
            results_7["decline"].update({"browser": browser_call_state(call["id"]), "focus": focus_window(), "app_running": bool(app_pid())})
        keep("md6-7-declined", f"Decline with the app swiped away: {json.dumps(results_7['decline'])}")

        # the caller cancels
        time.sleep(3)
        call = browser_call()
        waited, _ = ring_screen(30)
        browser.evaluate("moqui.call.leave().then(() => 'left')")
        results_7["canceled"] = {"ring_s": waited, "ring_gone_s": ring_gone(20)}
        keep("md6-7-canceled", f"the caller cancelled: {json.dumps(results_7['canceled'])}")

        # answered on another device of the user: the server's ringEnded (answered), by DebugRingReceiver on a real ring
        time.sleep(3)
        call = browser_call()
        waited, _ = ring_screen(30)
        adb("shell", "am", "broadcast", "-n", f"{APP}/.DebugRingReceiver", "--es", "kind", "ringEnded", "--es", "callSessionId", str(call["id"]), "--es", "reason", "answered")
        results_7["answered_elsewhere"] = {"ring_s": waited, "ring_gone_s": ring_gone(20)}
        browser.evaluate("moqui.call.leave().then(() => 'left')")
        keep("md6-7-answered-elsewhere", f"ringEnded (answered) on a real ring: {json.dumps(results_7['answered_elsewhere'])}")

        # Doze
        time.sleep(3)
        adb("shell", "dumpsys", "deviceidle", "force-idle", check=False)
        idle = adb("shell", "dumpsys", "deviceidle", "get", "deep", check=False).strip()
        call = browser_call()
        waited, _ = ring_screen(45)
        browser.evaluate("moqui.call.leave().then(() => 'left')")
        adb("shell", "dumpsys", "deviceidle", "unforce", check=False)
        results_7["doze"] = {"deep": idle, "ring_s": waited}
        keep("md6-7-doze", f"in Doze ({idle}): the ring after {waited} s")
    finally:
        unlock_phone()
        adb("shell", "locksettings", "clear", "--old", PIN, check=False)
        adb("shell", "dumpsys", "deviceidle", "unforce", check=False)
    problems = []
    if not results_7["debug_ring"]["seconds"] or not results_7["debug_ring"]["ended_s"]:
        problems.append(f"the debug ring {results_7['debug_ring']}")
    if not results_7["answered"]["flow"]["phone"]["in"].get("audio") or not results_7["answered"]["flow"]["browser"]["in"].get("audio"):
        problems.append(f"audio each way {results_7['answered']['flow']}")
    if results_7["hang_up"]["back_to_lock_s"] is None or results_7["hang_up"]["back_to_lock_s"] > 5:
        problems.append(f"the lock screen after the hang-up: {results_7['hang_up']}")
    if not results_7["decline"].get("ring_s") or results_7["decline"].get("focus", "").startswith("org.moqui.mobile/org.moqui.mobile.MainActivity"):
        problems.append(f"Decline: {results_7['decline']}")
    if not results_7["canceled"]["ring_gone_s"] or not results_7["answered_elsewhere"]["ring_gone_s"]:
        problems.append(f"ring ended: {results_7['canceled']}, {results_7['answered_elsewhere']}")
    if not results_7["doze"]["ring_s"]:
        problems.append(f"Doze: {results_7['doze']}")
    state["md6_7"] = results_7
    if problems:
        differs("md6-7", "; ".join(problems) + f" (seen {json.dumps(results_7)[:1500]})")
    else:
        passed("md6-7", json.dumps(results_7)[:1500])


def sign_in_step():
    """md6.droid signed in on the first server (through the relay), a personal device, with a code: the walk's start,
    and again after md6-11's revocation."""
    phone.connect()
    sign_in_api(SERVER1)
    keep("signed-in", f"signed in as {PHONE_USER} at {SERVER1}: {shell_state()}")


STEPS["sign-in"] = sign_in_step
STEPS["prep"] = prep
STEPS["md4-2"] = md4_2
STEPS["md4-3"] = md4_3
STEPS["md4-4"] = md4_4
STEPS["md4-5"] = md4_5
STEPS["md4-8"] = md4_8
STEPS["md5-1"] = md5_1
STEPS["md5-5"] = md5_5
STEPS["md5-6"] = md5_6
STEPS["md6-5"] = md6_5
STEPS["md6-6"] = md6_6
STEPS["md6-11"] = md6_11
STEPS["md6-12"] = md6_12
STEPS["md6-7"] = md6_7


def run_step(name, fn):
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
        if not opts.keep_going:
            raise



def main():
    wanted = [s for s in opts.steps.split(",") if s] or list(STEPS)
    os.makedirs(opts.evidence, exist_ok=True)
    phone.connect()
    try:
        for name in wanted:
            if name not in STEPS:
                fail(f"no step {name} (the steps: {', '.join(STEPS)})")
            run_step(name, STEPS[name])
    except Failed:
        pass
    finally:
        adb("shell", "rm", "-f", UI_DUMP, check=False)
        for label, result, note in results:
            print(f"  {result.upper():7} {label}: {note[:300]}")
    bad = [label for label, result, _ in results if result != "pass"]
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
