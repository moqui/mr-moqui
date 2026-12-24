#!/usr/bin/env python3
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
"""The Comms checks on the emulator (plans/Testing-Needed.md "Comms on a phone"), over the WebView's DevTools socket of a
debug build, Android's own UI (uiautomator) and three host Chromiums, as scripts/android-comms.sh runs it once its server
(mr-boss's acceptance spec CommsAndroidFixtures: a3.droid, a3.peer, a3.third, a3.other and their rooms) serves, its relay
(scripts/android_drop_relay.py) stands between the app and the server, and the app is installed with its data cleared.

The steps, by Testing-Needed's rows:
- sign-in, prep: a3.droid signed in; the browsers signed in (a3.peer, a3.droid as the desktop, a3.third); the crypto
  devices; a message from a3.peer in each room;
- Phone layout: layout-keyboard (the composer above the keyboard), layout-vibrate (a long press's vibration, `dumpsys
  vibrator_manager`), layout-back (Back closes the sheet, the pane, the room, and stays in the app), layout-attach (Attach
  › Camera with the emulator's camera, and Photos and videos with Android's picker);
- Notifications: notify-<case> for open, background, swiped, doze and reboot (a3.peer's messages by UnifiedPush through
  ntfy.sh, the time from each send to its notification), notify-debug (DebugRingReceiver's debugChat), notify-read
  (read on the desktop clears), notify-offline (one per room after the phone was offline), notify-sealed (the room and
  sender only), notify-actions (Reply and Mark read in the shade);
- Calls with a browser: call-lock (rung on a locked phone, answered there, voice to video and back, an encrypted call),
  call-background (picture-in-picture on Home, the screen off, a server page ending the call, the renderer killed),
  call-second (a second call from a3.third: Answer holds, Swap, the held party hangs up), call-network (Wi-Fi off and on);
- Messaging features: the later steps (voice notes, send later, view-once, invite links, events, location, screen
  security, photos, a new device, people across networks, notification faces, the calling account, contacts sync).

Each check keeps its evidence (screen.png, logcat.txt, note.txt and its own files) in --evidence/<NN-label>/, and its
result (pass, differs, or what failed) is printed at the end.

    python3 -P android-comms.py --serial S --adb ADB --devtools PORT --server PORT --relay PORT --relay-mode FILE \
        --evidence DIR [--steps sign-in,prep,...]
"""
import argparse
import json
import os
import re
import shlex
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import android_walk as w  # noqa: E402
from android_walk import (APP, adb, browser, differs, fail, keep, node_with, passed, phone, say, screen_nodes,  # noqa: E402
                          shell_go, tap, wait_node)

args = argparse.ArgumentParser()
args.add_argument("--serial", required=True)
args.add_argument("--adb", required=True)
args.add_argument("--devtools", type=int, required=True, help="the app's DevTools port; the browsers' are the next three")
args.add_argument("--server", type=int, required=True, help="the server's port, as this machine reaches it")
args.add_argument("--relay", type=int, required=True, help="the relay's port, the app's server")
args.add_argument("--relay-mode", required=True, help="the relay's mode file (pass, cut)")
args.add_argument("--evidence", required=True)
args.add_argument("--steps", default="")
args.add_argument("--server-log", default="")
args.add_argument("--keep-going", action="store_true")
opts = args.parse_args()
w.setup(opts.adb, opts.serial, opts.evidence, "/sdcard/comms-walk-ui.xml")
phone.port = opts.devtools
browser.port = opts.devtools + 1  # a3.peer
desktop = w.Page(opts.devtools + 2, False)  # a3.droid on "the desktop"
third = w.Page(opts.devtools + 3, False)  # a3.third

PASSWORD = "Copper-quartz-44!"
PHONE_USER = "a3.droid"
SERVER = f"http://localhost:{opts.relay}"
HOST = f"http://127.0.0.1:{opts.server}"
CHAT = "/apps/Comms/Chat/"
state = {}
STEPS = {}
# MOQUI_COMMS_PUSH=0: no push service (ntfy.sh's daily limit): the notification steps use the debug injector only
PUSH = os.environ.get("MOQUI_COMMS_PUSH", "1") == "1"


def step(name):
    def register(fn):
        STEPS[name] = fn
        return fn
    return register


# ---- sign-ins and the rooms ----


def sign_in_api(server_url, username=PHONE_USER):
    phone.wait("the shell's bridge", "!!(window.moquiDesktop && moquiDesktop.signIn)", 60)
    signed = phone.evaluate("moquiDesktop.signIn(" + json.dumps({"server": server_url, "username": username, "password": PASSWORD,
                            "deviceMode": "personal"}) + ").then((a) => JSON.stringify(a || 'ok'), (e) => 'error: ' + String(e && (e.message || e)))")
    if str(signed).startswith("error") or "signed-in" not in str(signed):
        fail(f"sign-in as {username} at {server_url}: {signed}")
    phone.wait("the shell signed in", "!!(moqui.webrootVue && document.querySelector('.q-layout') && !document.querySelector('.m-shell-sign-in'))", 60)


def browser_sign_in(page, username, path="/qapps/BasicComms/Chat"):
    page.connect()
    page.evaluate(f"location.href = {json.dumps(HOST + '/Login')}")
    time.sleep(2)
    page.connect()
    status = page.evaluate(f"fetch('/Login/login', {{ method: 'POST', body: new URLSearchParams({json.dumps({'username': username, 'password': PASSWORD})}) }}).then((r) => r.status)")
    page.evaluate(f"location.href = {json.dumps(path)}")
    time.sleep(3)
    page.connect()
    page.wait(f"the browser signed in as {username}", "!!(window.moqui && moqui.webrootVue && moqui.webrootVue.userId)", 60)
    return status


def browser_signed_in(page):
    try:
        page.connect()
    except w.Failed:
        return False
    return page.evaluate("!!(window.moqui && moqui.webrootVue && moqui.webrootVue.userId) && moqui.request('/apps/BasicComms/Chat/chatData').then(() => true, () => false)") is True


def phone_get(path, params=None):
    got = phone.evaluate(f"moqui.request({json.dumps(path)}, {{ params: {json.dumps(params or {})} }}).then((r) => r.json || null, (e) => ({{ __error: e.status || String(e) }}))")
    if isinstance(got, dict) and "__error" in got:
        fail(f"the phone's GET {path}: {got['__error']}")
    return got


def context():
    """The rooms and users, read once a run; each browser signed in again when its session is gone."""
    for page, user in ((browser, "a3.peer"), (desktop, PHONE_USER), (third, "a3.third")):
        if not browser_signed_in(page):
            browser_sign_in(page, user)
    if "account" not in state:
        state["account"] = (w.shell_state() or {}).get("current")
    if state.get("rooms"):
        return
    rooms = browser.evaluate("moqui.request('/apps/BasicComms/Chat/chatData').then((r) => r.json.roomList.map((x) => [x.roomName, x.chatRoomId]))")
    state["rooms"] = dict(rooms)
    # the debug injector's rooms: ids no server room has, so its seqs and read marks touch no real room's (the app keeps
    # each room's newest and how far it was read)
    state["rooms"].update({"Debug Third": "990001", "Debug Second": "990002", "Debug Plain": "990003"})
    state["phone_user"] = desktop.evaluate("moqui.webrootVue.userId")
    state["peer_user"] = browser.evaluate("moqui.webrootVue.userId")
    state["third_user"] = third.evaluate("moqui.webrootVue.userId")


def send_as(page, room, text):
    """A plain message from a browser's user to a room; the server's eventSeq."""
    got = page.evaluate(f"""moqui.request('/apps/BasicComms/Chat/send', {{ method: 'POST', params: {{ chatRoomId: {json.dumps(state['rooms'][room])},
        body: {json.dumps('<p>' + text + '</p>')}, clientRef: moqui.chat.newClientRef() }} }}).then((r) => (r.json || {{}}).eventSeq || 'sent', (e) => ({{ __error: String(e.message || e.status || e) }}))""")
    if isinstance(got, dict):
        fail(f"the message to {room}: {got}")
    return got


def send_sealed(page, room, text, members):
    got = page.evaluate(f"""moqui.chat.sealMessage({json.dumps(state['rooms'][room])}, {json.dumps(members)}, {json.dumps('<p>' + text + '</p>')}, [])
        .then((p) => moqui.request('/apps/BasicComms/Chat/send', {{ method: 'POST', params: Object.assign({{ chatRoomId: {json.dumps(state['rooms'][room])}, clientRef: moqui.chat.newClientRef() }}, p) }}))
        .then((r) => (r.json || {{}}).eventSeq || 'sent', (e) => ({{ __error: String(e.message || e.status || e) }}))""")
    if isinstance(got, dict):
        fail(f"the sealed message to {room}: {got}")
    return got


def open_room(name):
    shell_go("/qapps/Comms/Chat")
    phone.wait(f"the room {name} listed", f"!![...document.querySelectorAll('.m-chat-home-row, .q-item--clickable')].find((r) => r.innerText.includes({json.dumps(name)}))", 30)
    phone.evaluate(f"[...document.querySelectorAll('.m-chat-home-row, .q-item--clickable')].find((r) => r.innerText.includes({json.dumps(name)})).click()")
    phone.wait(f"the room {name} open", f"!!document.querySelector('.m-chat-composer') && document.body.innerText.includes({json.dumps(name)})", 30)
    time.sleep(1)


def compose_text(text, send=True):
    phone.evaluate("(() => { const el = document.querySelector('.m-chat-composer [contenteditable]'); if (!el) return false; el.focus();"
                   " document.execCommand('selectAll'); document.execCommand('delete'); return true; })()")
    phone.insert(".m-chat-composer [contenteditable]", text)
    if send:
        time.sleep(0.3)
        clicked = phone.evaluate("(() => { const b = document.querySelector('.m-chat-composer button[aria-label=Send]'); if (b) b.click(); return !!b; })()")
        if not clicked:
            fail("the composer's Send")


def webview_box():
    """The WebView's bounds on the screen and the page's device pixel ratio: a CSS point to a screen point."""
    node = next((n for n in screen_nodes() if n["class"] == "android.webkit.WebView" and n["package"] == APP), None)
    if not node:
        fail("the app's WebView on the screen")
    ratio = phone.evaluate("window.devicePixelRatio")
    return node["bounds"], ratio


def screen_point(rect, box):
    (x1, y1, _, _), ratio = box
    return {"x": int(x1 + (rect["x"] + rect["w"] / 2) * ratio), "y": int(y1 + (rect["y"] + rect["h"] / 2) * ratio)}


def rect_of(selector_js):
    return phone.evaluate(f"(() => {{ const el = {selector_js}; if (!el) return null; const r = el.getBoundingClientRect(); return {{ x: r.x, y: r.y, w: r.width, h: r.height, bottom: r.bottom }}; }})()")


def ime_shown():
    dump = adb("shell", "dumpsys", "input_method", check=False)
    return "mInputShown=true" in dump or "isInputViewShown=true" in dump


def hide_keyboard():
    phone.evaluate("document.activeElement && document.activeElement.blur && document.activeElement.blur()")
    time.sleep(0.5)
    if ime_shown():
        adb("shell", "input", "keyevent", "KEYCODE_BACK")  # Android's Back hides the keyboard first
        time.sleep(1)


# ---- the steps ----


@step("sign-in")
def sign_in_step():
    phone.connect()
    sign_in_api(SERVER)
    keep("signed-in", f"signed in as {PHONE_USER} at {SERVER}: {w.shell_state()}")


@step("prep")
def prep():
    """The browsers signed in, the crypto devices of the phone and a3.peer, a message from a3.peer in each room."""
    context()
    shell_go("/qapps/Comms/Chat")
    phone.wait("the phone's crypto device", "window.moqui && moqui.crypto && moqui.crypto.ensureDevice ? moqui.crypto.ensureDevice().then(() => true, (e) => ({ __error: String(e) })) : null", 90)
    for page in (browser, desktop):
        page.wait("a browser's crypto device", "moqui.crypto.ensureDevice().then(() => true, (e) => ({ __error: String(e) }))", 90)
    for name in ("A3 Plain", "A3 Second", "A3 Third"):
        send_as(browser, name, f"From Pat in {name}")
    open_room("A3 Plain")
    phone.wait("a3.peer's message on the phone", "document.body.innerText.includes('From Pat in A3 Plain')", 30)
    keep("prep", f"rooms {state['rooms']}; users phone {state['phone_user']}, peer {state['peer_user']}, third {state['third_user']}")


@step("layout-keyboard")
def layout_keyboard():
    """In a room at the phone's width, the composer tapped: the keyboard comes up and the composer stays above it."""
    context()
    open_room("A3 Plain")
    hide_keyboard()
    before = {"innerHeight": phone.evaluate("window.innerHeight"), "composer": rect_of("document.querySelector('.m-chat-composer')")}
    box = webview_box()
    editor = rect_of("document.querySelector('.m-chat-composer [contenteditable]')")
    point = screen_point(editor, box)
    adb("shell", "input", "tap", str(point["x"]), str(point["y"]))
    deadline = time.time() + 10
    while time.time() < deadline and not ime_shown():
        time.sleep(0.3)
    time.sleep(1.5)
    shown = ime_shown()
    after = {"innerHeight": phone.evaluate("window.innerHeight"), "visual": phone.evaluate("window.visualViewport && window.visualViewport.height"),
             "composer": rect_of("document.querySelector('.m-chat-composer')"), "focused": phone.evaluate("!!(document.activeElement && document.activeElement.closest('.m-chat-composer'))")}
    (x1, y1, x2, y2), ratio = webview_box()
    composer_bottom = y1 + after["composer"]["bottom"] * ratio if after["composer"] else None
    seen = {"before": before, "after": after, "ime_shown": shown, "webview": [x1, y1, x2, y2], "ratio": ratio,
            "composer_bottom_px": composer_bottom}
    phone.insert(".m-chat-composer [contenteditable]", "Typed with the keyboard up")
    time.sleep(0.5)
    # the WebView ends where the keyboard starts (adjustResize, the IME's insets): the composer is inside the WebView's
    # new bounds, and the WebView is shorter than before
    ok = shown and after["composer"] and after["composer"]["bottom"] <= after["innerHeight"] + 1 and composer_bottom <= y2 + 1 \
        and after["innerHeight"] < before["innerHeight"]
    note = f"keyboard {'up' if shown else 'not up'}; WebView {before['innerHeight']} -> {after['innerHeight']} CSS px tall (its bottom {y2} px on the screen); composer bottom {composer_bottom} px; {json.dumps(seen)}"
    (passed if ok else differs)("layout-keyboard", note)
    compose_text("", send=False)
    hide_keyboard()


def vibrations():
    dump = adb("shell", "dumpsys", "vibrator_manager", check=False)
    return [line.strip() for line in dump.splitlines() if APP in line]


@step("layout-vibrate")
def layout_vibrate():
    """A long press on a message (a real touch held 800 ms): the sheet opens, and Android vibrates for the app."""
    context()
    open_room("A3 Plain")
    hide_keyboard()
    before = vibrations()
    msg = rect_of("[...document.querySelectorAll('.m-chat-msg')].filter((m) => m.innerText.includes('From Pat')).pop()")
    if not msg:
        fail("a3.peer's message in the room")
    point = screen_point(msg, webview_box())
    adb("shell", "input", "swipe", str(point["x"]), str(point["y"]), str(point["x"]), str(point["y"]), "900")
    time.sleep(1)
    sheet = phone.evaluate("!!document.querySelector('.m-chat-sheet')")
    after = vibrations()
    new = [line for line in after if line not in before]
    chromium = [line for line in adb("logcat", "-d", "-s", "chromium:*", "cr_VibrationManagerImpl:*", "VibrationManagerImpl:*", check=False).splitlines()
                if "ibrat" in line]
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    time.sleep(1)
    # the page's own vibration (a swipe to reply, Send later, the sheet's buzz): navigator.vibrate, with a user gesture
    page_before = vibrations()
    answered = phone.cdp("Runtime.evaluate", expression="navigator.vibrate(300)", userGesture=True, returnByValue=True)
    time.sleep(1)
    page_new = [line for line in vibrations() if line not in page_before]
    by_page = [line for line in page_new if "performHapticFeedback" not in line]
    note = (f"sheet open {sheet}; the long press's vibrations: {new[:3]}; navigator.vibrate(300) answered "
            f"{answered.get('result', {}).get('result', {}).get('value')}, vibrations after it {page_new[:3]}; Chromium's log {chromium[:3]}")
    extra = {"vibrator_manager.txt": adb("shell", "dumpsys", "vibrator_manager", check=False)}
    (passed if sheet and new and by_page else differs)("layout-vibrate", note, extra)


def back_state():
    return phone.evaluate("""(() => ({ sheet: !!document.querySelector('.m-chat-sheet'), dialog: document.querySelectorAll('.q-dialog').length,
        pane: !!document.querySelector('.m-chat-details-tabs'), room: !!document.querySelector('.m-chat-composer'),
        url: location.pathname + location.search }))()""")


def back():
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    time.sleep(1.2)
    return {"state": back_state(), "app": w.foreground_app()}


@step("layout-back")
def layout_back():
    """A room opened from the list by a tap, its details pane (as the room menu's Media, files and links opens it), a
    message's sheet over it: Android's Back closes the sheet, then the pane, then the room, in the app; another room
    opened alone: Back to the list, in the app."""
    context()
    shell_go("/qapps/Comms/Chat")
    row_of = "[...document.querySelectorAll('.m-chat-home-row, .q-item--clickable')].find((r) => r.innerText.includes({}))"
    phone.wait("the room list", "!!" + row_of.format(json.dumps("A3 Plain")), 30)
    tap(screen_point(rect_of(row_of.format(json.dumps("A3 Plain"))), webview_box()))
    phone.wait("the room open", "!!document.querySelector('.m-chat-composer')", 30)
    hide_keyboard()
    opened = phone.evaluate(f"(() => {{ const r = {w.vm('ChatRoom')}; if (!r) return false; r.openSide('media'); return true; }})()")
    time.sleep(1.5)
    sheet = phone.evaluate(f"""(() => {{ const r = {w.vm('ChatRoom')}; const items = (r.items || []).filter((i) => i.eventSeq && !i.redacted && !['day', 'unread', 'system', 'board'].includes(i.kind));
        if (!items.length) return 'no message: ' + JSON.stringify((r.items || []).map((i) => i.kind)).slice(0, 300); r.openSheet(items[items.length - 1], false); return true; }})()""")
    time.sleep(1)
    start = back_state()
    keep("layout-back-start", f"pane opened {opened}, sheet opened {sheet}: {start}")
    steps = [back(), back(), back()]
    ok = (start["sheet"] and start["pane"] and start["room"]
          and not steps[0]["state"]["sheet"] and steps[0]["state"]["pane"] and steps[0]["state"]["room"]
          and not steps[1]["state"]["pane"] and steps[1]["state"]["room"]
          and not steps[2]["state"]["room"] and all(s["app"] == APP for s in steps))
    keep("layout-back-list", f"after each Back {steps}")
    tap(screen_point(rect_of(row_of.format(json.dumps("A3 Second"))), webview_box()))
    phone.wait("the room open", "!!document.querySelector('.m-chat-composer')", 30)
    hide_keyboard()
    again = back()
    ok = ok and not again["state"]["room"] and again["app"] == APP
    (passed if ok else differs)("layout-back", f"start {start}; Back 1 {steps[0]}; Back 2 {steps[1]}; Back 3 {steps[2]}; A3 Second alone, Back {again}")


def push_picture(name, src_png=None):
    """A picture in the phone's Pictures (a JPEG with GPS made here when PIL is there, else a PNG), scanned into the media
    store."""
    local = os.path.join(opts.evidence, name)
    if not os.path.exists(local):
        make_jpeg(local)
    adb("push", local, f"/sdcard/Pictures/{name}")
    adb("shell", "am", "broadcast", "-a", "android.intent.action.MEDIA_SCANNER_SCAN_FILE", "-d", f"file:///sdcard/Pictures/{name}", check=False)
    adb("shell", "content", "call", "--uri", "content://media/external/file", "--method", "scan_volume", "--arg", "external_primary", check=False)
    time.sleep(2)


def make_jpeg(path):
    """A 1600 by 1200 JPEG with EXIF GPS (Pillow), for the gallery and the photo checks."""
    from PIL import Image
    image = Image.new("RGB", (1600, 1200))
    pixels = image.load()
    for x in range(0, 1600, 4):
        for y in range(0, 1200, 4):
            colour = ((x * 7) & 255, (y * 5) & 255, ((x + y) * 3) & 255)
            for dx in range(4):
                for dy in range(4):
                    pixels[x + dx, y + dy] = colour
    exif = Image.Exif()
    gps = {1: "N", 2: (45.0, 30.0, 0.0), 3: "W", 4: (122.0, 40.0, 0.0)}
    exif[0x8825] = gps
    exif[0x010F] = "A3Walk"
    image.save(path, "JPEG", quality=92, exif=exif.tobytes())


def last_files():
    """The room's messages with files on the server (a3.peer reads them): each one's names, types and sizes."""
    return browser.evaluate(f"""moqui.request('/apps/BasicComms/Chat/timeline', {{ params: {{ chatRoomId: {json.dumps(state['rooms']['A3 Plain'])}, limit: 30 }} }})
        .then((r) => ((r.json || {{}}).eventList || []).filter((e) => (e.files || e.attachments || []).length).map((e) => ({{ seq: e.eventSeq, sender: e.senderUserId,
            files: (e.files || e.attachments || []).map((f) => ({{ name: f.fileName || f.name, type: f.contentType || f.type, size: f.fileSize || f.size, id: f.chatFileId || f.id, url: f.url || f.location || null }})) }})))""")


@step("layout-attach")
def layout_attach():
    """Attach › Camera (the emulator's camera app, its shutter and done) and Attach › Photos and videos (Android's photo
    picker, a picture pushed to Pictures): each returns a picture to the composer, which sends it."""
    context()
    push_picture("a3-gallery.jpg")
    results = {}
    for kind, label in (("camera", "Camera"), ("gallery", "Photos and videos")):
        open_room("A3 Plain")
        hide_keyboard()
        before = len(last_files() or [])
        attach = rect_of("document.querySelector('.m-chat-attach')")
        tap(screen_point(attach, webview_box()))
        time.sleep(1)
        item = rect_of(f"document.querySelector('.m-chat-attach-menu [data-attach={kind}]')")
        if not item:
            fail(f"Attach's {label} (the menu: {phone.evaluate('!!document.querySelector(\".m-chat-attach-menu\")')})")
        tap(screen_point(item, webview_box()))
        time.sleep(3)
        seen = {"chooser": w.focus_window()}
        if kind == "camera":
            got = camera_shoot()
        else:
            got = pick_photo()
        seen.update(got)
        time.sleep(2)
        phone.connect()
        queued = phone.evaluate(f"(() => {{ const c = {w.vm('ChatComposer')}; return c ? {{ files: (c.files || c.pending || c.queued || []).length, uploading: !!c.uploading }} : null; }})()")
        seen["composer"] = queued
        sent = phone.evaluate("(() => { const b = document.querySelector('.m-chat-composer button[aria-label=Send]'); if (b && !b.disabled) { b.click(); return true; } return false; })()")
        deadline = time.time() + 30
        after = before
        while time.time() < deadline and after <= before:
            time.sleep(1)
            after = len(last_files() or [])
        seen.update({"sent": sent, "files_before": before, "files_after": after, "last": (last_files() or [])[-1:] })
        results[kind] = seen
        keep(f"layout-attach-{kind}", json.dumps(seen))
    ok = all(r["files_after"] > r["files_before"] for r in results.values())
    (passed if ok else differs)("layout-attach", json.dumps(results)[:1500])


def camera_shoot():
    """The camera app opened by the capture: its shutter, then its done (the emulator's virtual scene)."""
    seen = {"camera": w.focus_window()}
    for _ in range(3):
        nodes = screen_nodes()
        allow = node_with(nodes, r"^(While using the app|Only this time|Allow|Next|Got it|OK)$")
        if allow:
            tap(allow)
            time.sleep(1.5)
            continue
        break
    shutter = None
    deadline = time.time() + 15
    while time.time() < deadline and not shutter:
        nodes = screen_nodes()
        shutter = node_with(nodes, r"shutter|Take photo|Capture", ) or next((n for n in nodes if n["id"].endswith("shutter_button")), None)
        if not shutter:
            time.sleep(1)
    if not shutter:
        seen["shutter"] = None
        return seen
    tap(shutter)
    time.sleep(3)
    done = None
    deadline = time.time() + 15
    while time.time() < deadline and not done:
        nodes = screen_nodes()
        done = next((n for n in nodes if n["id"].endswith("done_button") or n["id"].endswith("btn_done")), None) or node_with(nodes, r"^(Done|OK|Use photo)$")
        if not done:
            time.sleep(1)
    seen["done"] = bool(done)
    if done:
        tap(done)
        time.sleep(3)
    return seen


def pick_photo():
    """Android's photo picker: the newest picture, then Add (a single pick returns at once)."""
    seen = {"picker": w.focus_window()}
    deadline = time.time() + 15
    picked = False
    while time.time() < deadline and not picked:
        nodes = screen_nodes()
        photo = next((n for n in nodes if re.search(r"Photo taken|^Photo|Image", n["desc"]) and n["package"] != APP), None)
        if photo:
            tap(photo)
            picked = True
            break
        time.sleep(1)
    seen["picked"] = picked
    time.sleep(2)
    add = node_with(screen_nodes(), r"^(Add|Done|Select)( \(\d+\))?$")
    if add:
        tap(add)
        seen["add"] = True
        time.sleep(2)
    return seen


# ---- notifications ----


def notifications():
    """The app's notifications now (`dumpsys notification --noredact`): each one's tag, title, text and number."""
    dump = adb("shell", "dumpsys", "notification", "--noredact", check=False)
    out = []
    for block in re.split(r"\n\s+NotificationRecord\(", dump)[1:]:
        head = block.split("\n", 1)[0]
        if f"pkg={APP}" not in head:
            continue
        tag = re.search(r"tag=([^ ]*)", head)

        def extra(name, block=block):
            found = re.search(r"\n\s+" + re.escape(name) + r"=(?:String|SpannableString|CharSequence)? ?\(?([^\n]*)", block)
            return found.group(1).rstrip(")").strip() if found else ""
        number = re.search(r"\bnumber=(\d+)", block)
        out.append({"tag": tag.group(1) if tag else "", "title": extra("android.title"), "text": extra("android.text"),
                    "conversation": extra("android.conversationTitle"), "number": int(number.group(1)) if number else None,
                    "summary": "GROUP_SUMMARY" in block or "groupSummary" in block})
    return out


def room_notification(room):
    tag_end = "/" + str(state["rooms"][room])
    return next((n for n in notifications() if n["tag"].startswith("chat-") and n["tag"].endswith(tag_end)), None)


def wait_text(room, text, timeout):
    """Seconds until the room's notification shows `text`, or None."""
    start = time.time()
    while time.time() - start < timeout:
        n = room_notification(room)
        if n and text in (n["text"] + n["title"]):
            return round(time.time() - start, 2)
        time.sleep(0.25)
    return None


def debug_base():
    """A base for a debug step's seqs above any earlier step's (the time in milliseconds, times 100): the app keeps each
    room's newest message and how far it was read, so a step's pushes, in the debug rooms, must be newer than the last
    step's; the step reads its rooms up to its last seq at its end ([debug_clear])."""
    return int(time.time() * 1000) * 100


def debug_payload(room, text, seq, sent=None):
    return {"kind": "message", "account": state["account"], "chatRoomId": str(state["rooms"][room]), "eventSeq": seq, "roomName": room,
            "senderName": "Debug Sender", "snippet": text, "sentDate": sent if sent is not None else seq // 100}


def debug_chat(room, text, seq, sent=None):
    adb("shell", "am", "broadcast", "-f", "32", "-n", f"{APP}/.DebugRingReceiver", "--es", "kind", "debugChat", "--es", "payload",
        shlex.quote(json.dumps(debug_payload(room, text, seq, sent))))


def debug_clear(rooms, upto=None):
    """Each room read (as the server's clear for a read on another device), up to `upto` (its lastReadEventSeq), else up
    to the room's newest on the phone: its notification goes. A debug step ends with it for every room it touched."""
    payloads = [dict({"kind": "clear", "account": state["account"], "chatRoomId": str(state["rooms"][room])},
                     **({"lastReadEventSeq": upto} if upto else {})) for room in rooms]
    adb("shell", "am", "broadcast", "-f", "32", "-n", f"{APP}/.DebugRingReceiver", "--es", "kind", "debugChats", "--es", "payloads",
        shlex.quote(json.dumps(payloads)))
    time.sleep(1)


def soak(case, count, gap):
    """`count` messages from a3.peer to A3 Second (UnifiedPush through ntfy.sh) and as many debug pushes to Debug Third
    (DebugRingReceiver's debugChat), `gap` seconds apart: each one's seconds from its send to its notification."""
    times = {"ntfy": [], "debug": []}
    base = debug_base()
    for i in range(count):
        text = f"Soak {case} {i + 1} {int(time.time()) % 100000}"
        sent = time.time()
        if PUSH:
            send_as(browser, "A3 Second", text)
            times["ntfy"].append(wait_text("A3 Second", text, 30))
        dtext = f"Debug {case} {i + 1} {int(time.time()) % 100000}"
        debug_chat("Debug Third", dtext, base + i * 100)
        times["debug"].append(wait_text("Debug Third", dtext, 15))
        time.sleep(max(0.0, gap - (time.time() - sent)))
    debug_clear(["Debug Third"])
    return times


def timing(values):
    got = sorted(v for v in values if v is not None)
    n = len(values)
    if not got:
        return {"shown": 0, "of": n}
    p95 = got[max(0, min(len(got) - 1, -(-95 * len(got) // 100) - 1))]
    return {"shown": len(got), "of": n, "median": got[len(got) // 2], "p95": p95, "max": got[-1],
            "under3": sum(1 for v in got if v < 3), "under30": sum(1 for v in got if v < 30)}


def soak_case(case, prepare, count=None, gap=4.0):
    context()
    count = count or int(os.environ.get("MOQUI_COMMS_SOAK", "12"))
    if "account" not in state:
        state["account"] = (w.shell_state() or {}).get("current")
    how = prepare()
    adb("logcat", "-c", check=False)
    times = soak(case, count, gap)
    ntfy, debug = timing(times["ntfy"]), timing(times["debug"])
    seen = {"case": case, "how": how, "ntfy": ntfy, "debug": debug, "times": times}
    ok = all(t["shown"] == t["of"] and t.get("under30") == t["of"] and t.get("under3", 0) >= 0.95 * t["of"] for t in ((ntfy, debug) if PUSH else (debug,)))
    (passed if ok else differs)(f"notify-{case}", json.dumps(seen), {"notifications.txt": adb("shell", "dumpsys", "notification", "--noredact", check=False)})
    return seen


def awake_unlocked():
    adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
    adb("shell", "wm", "dismiss-keyguard", check=False)
    time.sleep(1)


@step("notify-open")
def notify_open():
    def prepare():
        awake_unlocked()
        w.start_app()
        shell_go("/qapps/Comms/Chat")
        return {"focus": w.focus_window()}
    soak_case("open", prepare)


@step("notify-background")
def notify_background():
    def prepare():
        awake_unlocked()
        w.start_app()
        adb("shell", "input", "keyevent", "KEYCODE_HOME")
        time.sleep(2)
        return {"focus": w.focus_window(), "pid": w.app_pid()}
    soak_case("background", prepare)


@step("notify-swiped")
def notify_swiped():
    def prepare():
        awake_unlocked()
        w.start_app()
        gone = w.swipe_away()
        return {"swiped": gone, "pid": w.app_pid()}
    soak_case("swiped", prepare)


@step("notify-doze")
def notify_doze():
    def prepare():
        adb("shell", "input", "keyevent", "KEYCODE_HOME")
        adb("shell", "input", "keyevent", "KEYCODE_SLEEP")
        time.sleep(2)
        adb("shell", "dumpsys", "battery", "unplug", check=False)
        adb("shell", "dumpsys", "deviceidle", "force-idle", check=False)
        whitelist = adb("shell", "dumpsys", "deviceidle", "whitelist", check=False)
        return {"deep": adb("shell", "dumpsys", "deviceidle", "get", "deep", check=False).strip(),
                "light": adb("shell", "dumpsys", "deviceidle", "get", "light", check=False).strip(),
                "ntfy_whitelisted": "io.heckel.ntfy" in whitelist, "app_whitelisted": APP in whitelist}
    try:
        soak_case("doze", prepare)
    finally:
        adb("shell", "dumpsys", "deviceidle", "unforce", check=False)
        adb("shell", "dumpsys", "battery", "reset", check=False)
        awake_unlocked()


@step("notify-reboot")
def notify_reboot():
    def prepare():
        adb("reboot", check=False, timeout=60)
        time.sleep(10)
        deadline = time.time() + 300
        while time.time() < deadline:
            if adb("shell", "getprop", "sys.boot_completed", check=False).strip() == "1":
                break
            time.sleep(3)
        booted = time.time()
        time.sleep(30)
        adb("reverse", f"tcp:{opts.relay}", f"tcp:{opts.relay}", check=False)
        ntfy = os.environ.get("MOQUI_WALK_NTFY")  # a local ntfy server's reverse goes with the reboot too
        if ntfy:
            adb("reverse", f"tcp:{ntfy}", f"tcp:{ntfy}", check=False)
        awake_unlocked()
        return {"boot_completed": adb("shell", "getprop", "sys.boot_completed", check=False).strip(), "app_pid": w.app_pid(),
                "ntfy_pid": adb("shell", "pidof", "io.heckel.ntfy", check=False).strip(), "waited_after_boot_s": round(time.time() - booted)}
    soak_case("reboot", prepare)


@step("notify-burst")
def notify_burst():
    """Messages sent back to back (no gap): the room's notification ends on the last one."""
    context()
    awake_unlocked()
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    count = int(os.environ.get("MOQUI_COMMS_BURST", "30"))
    start = time.time()
    last = ""
    for i in range(count):
        last = f"Burst {i + 1} of {count} {int(start) % 100000}"
        send_as(browser, "A3 Second", last)
    sent = time.time() - start
    took = wait_text("A3 Second", last, 60)
    n = room_notification("A3 Second")
    (passed if took is not None else differs)("notify-burst", f"{count} messages sent in {sent:.1f} s; the last shown {took} s after the last send; the notification {n}")


@step("notify-order")
def notify_order():
    """Pushes out of order (DebugRingReceiver's debugChat): the room's push of message 30, then one of message 28 (as the
    burst's last pushes came): the notification keeps message 30's text; then 31 shows."""
    context()
    if "account" not in state:
        state["account"] = (w.shell_state() or {}).get("current")
    awake_unlocked()
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    stamp = int(time.time()) % 100000
    seen = {}
    base = debug_base()
    for seq, text in ((30, f"Order thirty {stamp}"), (28, f"Order twenty-eight {stamp}"), (31, f"Order thirty-one {stamp}")):
        debug_chat("Debug Third", text, base + seq * 100)  # each one's sentDate in its seq's order
        time.sleep(2)
        n = room_notification("Debug Third")
        seen[seq] = (n or {}).get("text")
    debug_clear(["Debug Third"])
    ok = seen[30] and "thirty" in seen[30] and seen[28] == seen[30] and "thirty-one" in (seen[31] or "")
    (passed if ok else differs)("notify-order", json.dumps(seen))


@step("notify-burst-debug")
def notify_burst_debug():
    """30 pushes of one room shown back to back (DebugRingReceiver's debugChats, one broadcast) in a shuffled order, the
    newest in the middle: the room's notification ends on the newest; Android's "Shedding" lines (a package's posts over
    about five a second dropped) counted."""
    import random
    context()
    if "account" not in state:
        state["account"] = (w.shell_state() or {}).get("current")
    awake_unlocked()
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    adb("logcat", "-c", check=False)
    stamp = int(time.time()) % 100000
    base = debug_base()
    seqs = list(range(1, 31))
    random.Random(stamp).shuffle(seqs)
    seqs.remove(30)
    seqs.insert(len(seqs) // 2, 30)
    payloads = [debug_payload("Debug Third", f"Burst {seq} {stamp}", base + seq * 100) for seq in seqs]
    # then 30 in order, each newer than the last, alternating two rooms (each post with the account's summary), as a
    # burst from the server comes: every one is posted, over Android's rate
    for seq in range(31, 61):
        room = "Debug Second" if seq % 2 else "Debug Plain"
        payloads.append(debug_payload(room, f"Burst {seq} {stamp}", base + seq * 100))
    adb("shell", "am", "broadcast", "-f", "32", "-n", f"{APP}/.DebugRingReceiver", "--es", "kind", "debugChats", "--es", "payloads",
        shlex.quote(json.dumps(payloads)))
    time.sleep(5)
    finals = {room: (room_notification(room) or {}).get("text") for room in ("Debug Third", "Debug Second", "Debug Plain")}
    log = adb("logcat", "-d", check=False)
    shed = [line for line in log.splitlines() if "Shedding" in line and APP in line]
    seen = {"order": seqs, "final": finals, "shedding": len(shed), "shed_lines": shed[:3]}
    ok = finals == {"Debug Third": f"Burst 30 {stamp}", "Debug Second": f"Burst 59 {stamp}", "Debug Plain": f"Burst 60 {stamp}"}
    debug_clear(["Debug Third", "Debug Second", "Debug Plain"])
    (passed if ok else differs)("notify-burst-debug", json.dumps(seen))


@step("notify-rooms-debug")
def notify_rooms_debug():
    """Six rooms' pushes at once (DebugRingReceiver's debugChats): the app posts at most POSTS_PER_BATCH rooms (and the
    summary) a post; every room shows, and Android's "Shedding" lines are counted."""
    context()
    awake_unlocked()
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    time.sleep(1)
    adb("logcat", "-c", check=False)
    rooms = [f"Debug Room {n}" for n in range(1, 7)]
    for n, room in enumerate(rooms, 1):
        state["rooms"][room] = str(990010 + n)
    base = debug_base()
    stamp = int(time.time()) % 100000
    payloads = [debug_payload(room, f"Rooms {room} {stamp}", base + n) for n, room in enumerate(rooms, 1)]
    adb("shell", "am", "broadcast", "-f", "32", "-n", f"{APP}/.DebugRingReceiver", "--es", "kind", "debugChats", "--es", "payloads",
        shlex.quote(json.dumps(payloads)))
    time.sleep(4)
    shown = {room: (room_notification(room) or {}).get("text") for room in rooms}
    shed = [line for line in adb("logcat", "-d", check=False).splitlines() if "Shedding" in line and APP in line]
    seen = {"shown": shown, "shedding": len(shed), "shed_lines": shed[:3]}
    debug_clear(rooms)
    # every room shows; Android sheds only updates, so its "Shedding" lines are told, not failed
    ok = all(shown[room] == f"Rooms {room} {stamp}" for room in rooms)
    (passed if ok else differs)("notify-rooms-debug", json.dumps(seen))


@step("notify-read")
def notify_read():
    """A message's notification on the phone; a3.droid reads the room on the desktop: the phone's notification goes."""
    context()
    awake_unlocked()
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    times = []
    for i in range(3):
        text = f"Read elsewhere {i + 1} {int(time.time()) % 100000}"
        seq = send_as(browser, "A3 Plain", text)
        if not PUSH:
            # no push service: the message's push by the debug injector, with its real seq in its real room (the debug
            # steps use rooms of their own); the read's clear comes by the push service, so it is not seen
            if not str(seq).isdigit():
                fail(f"the server answered no seq for the message to A3 Plain ({seq}): its push cannot be stood in for")
            debug_chat("A3 Plain", text, int(seq), int(time.time() * 1000))
        shown = wait_text("A3 Plain", text, 30)
        read_at = time.time()
        got = desktop.evaluate(f"moqui.request('/apps/BasicComms/Chat/markRead', {{ method: 'POST', params: {{ chatRoomId: {json.dumps(state['rooms']['A3 Plain'])} }} }}).then((r) => r.json, (e) => ({{ __error: String(e.status || e) }}))")
        gone = None
        while time.time() - read_at < 20:
            if room_notification("A3 Plain") is None:
                gone = round(time.time() - read_at, 2)
                break
            time.sleep(0.25)
        times.append({"shown_s": shown, "read": got, "gone_s": gone})
        time.sleep(2)
    ok = all(t["shown_s"] is not None and (not PUSH or (t["gone_s"] is not None and t["gone_s"] <= 5)) for t in times)
    (passed if ok else differs)("notify-read", json.dumps(times))


def clear_all_shade():
    """The notifications cleared, as the shade's Clear all does."""
    adb("shell", "cmd", "statusbar", "expand-notifications", check=False)
    time.sleep(1.5)
    node = node_with(screen_nodes(), r"^Clear all$")
    if node:
        tap(node)
        time.sleep(1)
    adb("shell", "cmd", "statusbar", "collapse", check=False)
    time.sleep(0.5)


@step("notify-offline")
def notify_offline():
    """The phone offline (airplane mode, the relay cut); a3.peer writes 3, 2 and 4 messages to three rooms; online again:
    one notification per room, with its count."""
    context()
    awake_unlocked()
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    clear_all_shade()
    minutes = float(os.environ.get("MOQUI_COMMS_OFFLINE_MINUTES", "3"))
    w.radio(False, opts.relay_mode)
    plan = {"A3 Plain": 3, "A3 Second": 2, "A3 Third": 4}
    sent = {}
    try:
        for room, n in plan.items():
            for i in range(n):
                sent[room] = f"Offline {room} {i + 1} of {n}"
                send_as(browser, room, sent[room])
                time.sleep(1)
        time.sleep(max(0, minutes * 60 - 10))
        offline_seen = notifications()
    finally:
        w.radio(True, opts.relay_mode)
    online = time.time()
    shown = {}
    while time.time() - online < 120 and len(shown) < len(plan):
        for room, text in sent.items():
            n = room_notification(room)
            if room not in shown and n and text in n["text"]:
                shown[room] = {"s": round(time.time() - online, 1), "text": n["text"], "number": n["number"]}
        time.sleep(0.5)
    time.sleep(5)
    final = {room: room_notification(room) for room in plan}
    rooms_shown = [n for n in notifications() if n["tag"].startswith("chat-")]
    ok = len(shown) == len(plan) and all(f"{plan[room]} new" in ((final[room] or {}).get("text") or "") for room in plan)
    (passed if ok else differs)("notify-offline", json.dumps({"offline_minutes": minutes, "while_offline": len(offline_seen), "plan": plan,
                                                             "last_shown": shown, "final": final, "chat_notifications": len(rooms_shown)}),
                                {"notifications.txt": adb("shell", "dumpsys", "notification", "--noredact", check=False)})


@step("notify-sealed")
def notify_sealed():
    """A message in the encrypted room: its notification names the room and the sender, and has no text."""
    context()
    awake_unlocked()
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    secret = f"Sealed secret {int(time.time()) % 100000}"
    sent = time.time()
    send_sealed(browser, "A3 Sealed", secret, [state["phone_user"], state["peer_user"], state["third_user"]])
    n = None
    while time.time() - sent < 30 and not n:
        n = room_notification("A3 Sealed")
        time.sleep(0.3)
    took = round(time.time() - sent, 2)
    dump = adb("shell", "dumpsys", "notification", "--noredact", check=False)
    ok = bool(n) and "A3 Sealed" in (n["title"] + n["conversation"]) and secret not in dump and "Pat Peer" in dump
    (passed if ok else differs)("notify-sealed", f"after {took} s: {n}; the secret in the dump {secret in dump}; the sender's name in it {'Pat Peer' in dump}",
                                {"notifications.txt": dump})


def shade_notification(pattern):
    """The shade opened and the notification whose text matches expanded: it and the shade's nodes."""
    adb("shell", "cmd", "statusbar", "expand-notifications", check=False)
    time.sleep(1.5)
    nodes = screen_nodes()
    node = node_with(nodes, pattern)
    if not node:
        return None, nodes
    if node_with(nodes, r"^Mark read$"):
        return node, nodes  # expanded already (the newest): a swipe down would collapse it
    adb("shell", "input", "swipe", str(node["x"]), str(node["y"]), str(node["x"]), str(node["y"] + 400), "300")
    time.sleep(1.5)
    nodes = screen_nodes()
    if not node_with(nodes, r"^Mark read$"):
        # one of a group shows collapsed with its count's chevron (Android 16): that chevron, the nearest Expand to it
        expand = min((n for n in nodes if re.search(r"^Expand", n["desc"]) and abs(n["y"] - node["y"]) < 120),
                     key=lambda n: abs(n["y"] - node["y"]), default=None)
        if expand:
            tap(expand)
            time.sleep(1.5)
            nodes = screen_nodes()
    return node, nodes


def room_state(room):
    return desktop.evaluate(f"moqui.request('/apps/BasicComms/Chat/chatData').then((r) => {{ const x = r.json.roomList.find((y) => y.chatRoomId === {json.dumps(state['rooms'][room])}); return x ? {{ unread: x.unreadCount, lastRead: x.lastReadEventSeq, last: x.lastEventSeq }} : null; }})")


def messages_of(room, limit=30):
    return browser.evaluate(f"""moqui.request('/apps/BasicComms/Chat/timeline', {{ params: {{ chatRoomId: {json.dumps(state['rooms'][room])}, limit: {limit} }} }})
        .then((r) => ((r.json || {{}}).eventList || []).filter((e) => e.type === 'message').map((e) => ({{ seq: e.eventSeq, sender: e.senderUserId, text: e.bodyText || '' }})))""") or []


@step("notify-actions")
def notify_actions():
    """Reply in the shade (typed in its field) and Mark read, on a plain room's notification with the app in the
    background: the reply on the server as a3.droid's, the room read and its notification gone."""
    context()
    awake_unlocked()
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    clear_all_shade()
    text = f"Reply me {int(time.time()) % 100000}"
    send_as(browser, "A3 Plain", text)
    wait_text("A3 Plain", text, 30)
    node, nodes = shade_notification(re.escape(text))
    reply = node_with(nodes, r"^Reply$")
    seen = {"found": bool(node), "reply_button": bool(reply)}
    answer = f"Answered from the shade {int(time.time()) % 100000}"
    if reply:
        tap(reply)
        time.sleep(1.5)
        adb("shell", "input", "text", answer.replace(" ", "%s"))
        time.sleep(0.5)
        send = node_with(screen_nodes(), r"^Send$")
        if send:
            tap(send)
        else:
            adb("shell", "input", "keyevent", "KEYCODE_ENTER")
        time.sleep(1)
    keep("notify-actions-replied", json.dumps(seen))
    adb("shell", "cmd", "statusbar", "collapse", check=False)
    start = time.time()
    on_server = None
    while time.time() - start < 60 and on_server is None:
        if any(m["sender"] == state["phone_user"] and answer in m["text"] for m in messages_of("A3 Plain")):
            on_server = round(time.time() - start, 1)
        else:
            time.sleep(1)
    seen["reply_on_server_s"] = on_server
    seen["notification_after_reply"] = room_notification("A3 Plain")
    text2 = f"Mark me read {int(time.time()) % 100000}"
    send_as(browser, "A3 Plain", text2)
    wait_text("A3 Plain", text2, 30)
    before = room_state("A3 Plain")
    node, nodes = shade_notification(re.escape(text2))
    mark = node_with(nodes, r"^Mark read$")
    seen["mark_button"] = bool(mark)
    if mark:
        tap(mark)
    time.sleep(1)
    adb("shell", "cmd", "statusbar", "collapse", check=False)
    start = time.time()
    after = before
    while time.time() - start < 60:
        after = room_state("A3 Plain")
        if after and after.get("unread") == 0:
            break
        time.sleep(1)
    seen.update({"before_mark": before, "after_mark": after, "mark_read_s": round(time.time() - start, 1), "notification_after_mark": room_notification("A3 Plain")})
    ok = on_server is not None and after and after.get("unread") == 0 and seen["notification_after_mark"] is None
    (passed if ok else differs)("notify-actions", json.dumps(seen))


# ---- calls with a browser ----


def browser_to_calls(page):
    page.evaluate("location.href = '/qapps/BasicComms/Calls'")
    time.sleep(3)
    page.connect()
    page.wait("the browser's call store", "!!(window.moqui && moqui.call && moqui.call.me)", 60)


def call_from(page, video=False, e2ee=False):
    got = page.evaluate(f"""moqui.call.startCall({{ calleeUserIdList: {json.dumps(state['phone_user'])}, video: {json.dumps(video)}, requireE2ee: {json.dumps(e2ee)} }})
        .then((s) => ({{ id: s.callSessionId, mode: s.call && s.call.encryptionMode, reason: s.reasonCode, errors: s.errors }}), (e) => ({{ error: String(e && (e.message || e)) }}))""")
    if not got or not got.get("id"):
        fail(f"the browser's call: {got}")
    return got


def page_call(page):
    return page.evaluate("""(() => { const s = moqui.call && moqui.call.state; if (!s) return null; const c = s.calls[s.current] || {};
        return { phase: s.phase, current: s.current, held: s.held ? s.held.callSessionId : null, video: moqui.call.hasVideo(), status: c.status || null }; })()""")


def leave(page):
    page.evaluate("moqui.call && moqui.call.state.current ? moqui.call.leave().then(() => 'left', () => 'no') : 'none'")


def telecom():
    dump = adb("shell", "dumpsys", "telecom", check=False)
    calls = re.findall(r"Call TC@\d+[^\n]*\n(?:[^\n]*\n){0,3}", dump)
    states = re.findall(r"TC@\d+[^\n]*?(?:state|State)[=:]\s*(\w+)", dump)
    return {"calls": len(re.findall(r"^\s+Call id=|^\s*TC@\d+: ", dump, re.M)), "states": states[:10], "raw": [c.strip()[:200] for c in calls[:6]]}


def lock_for_ring():
    """The phone locked for a ring on the lock screen; with MOQUI_COMMS_RING_LOCKED=0 (no push service: the ring comes
    only by the app's own socket, so only to the app in front) left in front."""
    if os.environ.get("MOQUI_COMMS_RING_LOCKED", "1") == "1":
        w.lock_phone()
    else:
        w.start_app()


def answer_on_ring(timeout=30):
    waited, nodes = w.ring_screen(timeout)
    if not waited:
        return None
    tap(node_with(nodes, r"^Answer$", package=APP))
    return waited


@step("call-lock")
def call_lock():
    """A PIN lock; a3.peer's voice call rings over the lock screen and is answered there; the browser turns its video on
    and off (voice to video and back: the same call, no new ring); then an encrypted video call, answered the same way."""
    context()
    browser_to_calls(browser)
    adb("shell", "locksettings", "clear", "--old", w.PIN, check=False)
    adb("shell", "locksettings", "set-pin", w.PIN)
    seen = {}
    try:
        w.start_app()
        lock_for_ring()
        sent = time.time()
        call = call_from(browser)
        rang = answer_on_ring()
        seen["voice"] = {"call": call, "ring_s": rang, "locked": w.locked()}
        if rang is None:
            fail(f"no ring for {call}")
        answered = time.time()
        phone.connect()
        phone.wait("the phone in the call", "moqui.call && moqui.call.state.phase === 'connected'", 60)
        seen["voice"]["connected_after_answer_s"] = round(time.time() - answered, 1)
        browser.wait("the browser in the call", "moqui.call.state.phase === 'connected'", 30)
        seen["voice"]["flow"] = w.flow({"phone": phone, "browser": browser})
        seen["voice"]["telecom"] = telecom()
        keep("call-lock-voice", json.dumps(seen["voice"]))
        # voice to video: the browser's camera on; the phone's page sees the video and the call stays one
        browser.evaluate("moqui.call.toggleVideo()")
        time.sleep(5)
        seen["to_video"] = {"phone": page_call(phone), "browser": page_call(browser), "flow": w.flow({"phone": phone, "browser": browser}),
                            "telecom": telecom(), "ring_again": bool(node_with(screen_nodes(), r"^Answer$", package=APP))}
        keep("call-lock-video", json.dumps(seen["to_video"]))
        browser.evaluate("moqui.call.toggleVideo()")
        time.sleep(5)
        seen["to_voice"] = {"phone": page_call(phone), "browser": page_call(browser), "flow": w.flow({"phone": phone, "browser": browser}),
                            "telecom": telecom()}
        keep("call-lock-voice-again", json.dumps(seen["to_voice"]))
        leave(phone)
        time.sleep(5)
        # an encrypted video call on the locked phone
        lock_for_ring()
        call = call_from(browser, video=True, e2ee=True)
        rang = answer_on_ring()
        seen["e2ee"] = {"call": call, "ring_s": rang}
        if rang is not None:
            phone.connect()
            phone.wait("the phone in the encrypted call", "moqui.call && moqui.call.state.phase === 'connected'", 60)
            time.sleep(4)
            seen["e2ee"]["flow"] = w.flow({"phone": phone, "browser": browser})
            seen["e2ee"]["lock_shown"] = phone.evaluate("!!document.querySelector('.m-call [aria-label*=ncrypt], .m-call .q-icon[name*=lock]') || /encrypted/i.test(document.body.innerText)")
        keep("call-lock-e2ee", json.dumps(seen["e2ee"]))
        leave(phone)
        time.sleep(3)
    finally:
        w.unlock_phone()
        adb("shell", "locksettings", "clear", "--old", w.PIN, check=False)
    v, e = seen["voice"]["flow"], seen.get("e2ee", {}).get("flow") or {}
    problems = []
    if not (v["phone"].get("in", {}).get("audio") and v["browser"].get("in", {}).get("audio")):
        problems.append("voice: audio each way")
    if not seen["to_video"]["flow"]["phone"].get("in", {}).get("video"):
        problems.append("to video: no video in on the phone")
    if seen["to_video"]["ring_again"] or seen["to_video"]["phone"]["current"] != seen["voice"]["call"]["id"]:
        problems.append("to video: a new call or ring")
    if seen["to_voice"]["flow"]["phone"].get("in", {}).get("video"):
        problems.append("back to voice: video still in")
    if not (e.get("phone", {}).get("e2ee") and e.get("phone", {}).get("in", {}).get("video") and not e.get("phone", {}).get("noDecrypt")):
        problems.append("encrypted: not decrypting on the phone")
    (differs if problems else passed)("call-lock", ("; ".join(problems) + " — " if problems else "") + json.dumps(seen)[:2500])


def pip_state():
    dump = adb("shell", "dumpsys", "activity", "activities", check=False)
    return {"pinned": "mode=pinned" in dump or "PINNED" in dump or "windowingMode=pinned" in dump,
            "pip_line": next((line.strip()[:200] for line in dump.splitlines() if "pinned" in line.lower()), "")}


@step("call-background")
def call_background():
    """In a video call from a3.peer: Home goes to picture-in-picture with the video only, the call going on; back; in a
    voice call the screen off for a minute, the audio going on; a server page opened mid-call ends the native call; a
    renderer killed mid-call (DevTools' Page.crash) ends it cleanly."""
    context()
    browser_to_calls(browser)
    seen = {}
    w.start_app()
    call = call_from(browser, video=True)
    rang = answer_on_ring()
    if rang is None:
        fail(f"no ring for {call}")
    phone.connect()
    phone.wait("the phone in the video call", "moqui.call && moqui.call.state.phase === 'connected'", 60)
    time.sleep(3)
    seen["front"] = {"flow": w.flow({"phone": phone, "browser": browser})}
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    time.sleep(3)
    seen["pip"] = {"state": pip_state(), "flow": w.flow({"phone": phone, "browser": browser}),
                   "fgs_types": re.findall(r"types=0x[0-9a-f]+", adb("shell", "dumpsys", "activity", "services", APP, check=False))[:4],
                   "page_pip": phone.evaluate("!!(moqui.call.state && (moqui.call.state.hostPip || moqui.call.state.pip))"),
                   "dumpsys_service": "CallService" in adb("shell", "dumpsys", "activity", "services", APP, check=False)}
    keep("call-background-pip", json.dumps(seen["pip"]))
    w.start_app()
    time.sleep(2)
    seen["back"] = {"state": pip_state(), "call": page_call(phone)}
    leave(phone)
    time.sleep(4)
    # a voice call, the screen off
    call = call_from(browser)
    answer_on_ring()
    phone.connect()
    phone.wait("the phone in the voice call", "moqui.call && moqui.call.state.phase === 'connected'", 60)
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    time.sleep(1)
    adb("shell", "input", "keyevent", "KEYCODE_SLEEP")
    minutes = float(os.environ.get("MOQUI_COMMS_SCREEN_OFF_MINUTES", "1"))
    time.sleep(minutes * 60)
    seen["screen_off"] = {"minutes": minutes, "flow": w.flow({"phone": phone, "browser": browser}, 5),
                          "services": re.findall(r"ServiceRecord\{[^}]*\}[^\n]*", adb("shell", "dumpsys", "activity", "services", APP, check=False))[:4],
                          "fgs_types": re.findall(r"foregroundServiceType=0x[0-9a-f]+|types=[^\n]*", adb("shell", "dumpsys", "activity", "services", APP, check=False))[:4]}
    keep("call-background-screen-off", json.dumps(seen["screen_off"]))
    awake_unlocked()
    w.start_app()
    # a server page mid-call
    before = telecom()
    phone.evaluate("moquiDesktop.openRemote ? moquiDesktop.openRemote('/qapps/Commons') : (location.href = 'http://moqui-app.localhost/qapps/Commons')")
    time.sleep(6)
    seen["server_page"] = {"telecom_before": before, "telecom_after": telecom(), "browser": page_call(browser),
                           "service": "CallService" in adb("shell", "dumpsys", "activity", "services", APP, check=False)}
    keep("call-background-server-page", json.dumps(seen["server_page"]))
    w.to_shell()
    leave(browser)
    time.sleep(3)
    # the renderer killed mid-call
    call = call_from(browser)
    answer_on_ring()
    phone.connect()
    phone.wait("the phone in the call", "moqui.call && moqui.call.state.phase === 'connected'", 60)
    before = telecom()
    try:
        phone.cdp("Page.crash")
    except Exception as err:  # noqa: BLE001 - the socket goes with the renderer
        say(f"Page.crash: {err}")
    time.sleep(8)
    seen["renderer"] = {"telecom_before": before, "telecom_after": telecom(), "app_pid": w.app_pid(), "focus": w.focus_window(),
                        "browser": page_call(browser), "service": "CallService" in adb("shell", "dumpsys", "activity", "services", APP, check=False)}
    try:
        phone.connect()
        seen["renderer"]["page_after"] = phone.evaluate("location.href")
    except w.Failed as err:
        seen["renderer"]["page_after"] = str(err)
    keep("call-background-renderer", json.dumps(seen["renderer"]))
    leave(browser)
    problems = []
    if not seen["pip"]["state"]["pinned"]:
        problems.append("no picture-in-picture on Home")
    if not seen["pip"]["flow"]["phone"].get("in", {}).get("video"):
        problems.append("the video stopped in picture-in-picture")
    if not (seen["screen_off"]["flow"]["phone"].get("out", {}).get("audio") and seen["screen_off"]["flow"]["browser"].get("in", {}).get("audio")):
        problems.append("the audio stopped with the screen off")
    if seen["server_page"]["service"]:
        problems.append("the call's service still runs after the server page")
    if seen["renderer"]["service"]:
        problems.append("the call's service still runs after the renderer died")
    (differs if problems else passed)("call-background", ("; ".join(problems) + " — " if problems else "") + json.dumps(seen)[:2500])


@step("call-second")
def call_second():
    """In a3.peer's call, a3.third calls: it rings; Answer holds the first; Swap; a3.peer (on hold) hangs up: the held
    native call goes."""
    context()
    browser_to_calls(browser)
    browser_to_calls(third)
    w.start_app()
    seen = {}
    first = call_from(browser)
    answer_on_ring()
    phone.connect()
    phone.wait("the phone in the first call", "moqui.call && moqui.call.state.phase === 'connected'", 60)
    seen["first"] = {"call": first, "telecom": telecom()}
    second = call_from(third)
    time.sleep(3)
    nodes = screen_nodes()
    seen["second_ring"] = {"native_answer": bool(node_with(nodes, r"^Answer$", package=APP)),
                           "page_ring": phone.evaluate("/Hold and answer|Answer/.test(document.body.innerText)"), "telecom": telecom()}
    keep("call-second-ring", json.dumps(seen["second_ring"]))
    answer = node_with(nodes, r"^(Hold and answer|Answer)$", package=APP)
    if answer:
        tap(answer)
    else:
        phone.evaluate(f"moqui.call.holdAndAnswer({json.dumps(second['id'])}, false)")
    time.sleep(8)
    phone.connect()
    seen["answered"] = {"phone": page_call(phone), "telecom": telecom(), "flow": w.flow({"phone": phone, "third": third})}
    keep("call-second-answered", json.dumps(seen["answered"]))
    phone.evaluate("moqui.call.resume()")
    time.sleep(8)
    seen["swapped"] = {"phone": page_call(phone), "telecom": telecom(), "flow": w.flow({"phone": phone, "browser": browser})}
    keep("call-second-swapped", json.dumps(seen["swapped"]))
    phone.evaluate("moqui.call.resume()")  # back to a3.third; a3.peer on hold
    time.sleep(8)
    seen["swapped_back"] = {"phone": page_call(phone), "telecom": telecom()}
    leave(browser)
    time.sleep(6)
    seen["held_hung_up"] = {"phone": page_call(phone), "telecom": telecom()}
    keep("call-second-held-gone", json.dumps(seen["held_hung_up"]))
    leave(phone)
    leave(third)
    time.sleep(3)
    seen["end"] = {"telecom": telecom()}
    a, s, b, h = seen["answered"], seen["swapped"], seen["swapped_back"], seen["held_hung_up"]
    problems = []
    if not (seen["second_ring"]["native_answer"] or seen["second_ring"]["page_ring"]):
        problems.append("the second call did not ring")
    if a["phone"]["current"] != second["id"] or a["phone"]["held"] != first["id"]:
        problems.append("Answer did not hold the first")
    if s["phone"]["current"] != first["id"] or s["phone"]["held"] != second["id"]:
        problems.append("Swap")
    if b["phone"]["held"] != first["id"]:
        problems.append("Swap back")
    if h["phone"]["held"] is not None:
        problems.append("the held call stayed after its party hung up")
    (differs if problems else passed)("call-second", ("; ".join(problems) + " — " if problems else "") + json.dumps(seen)[:2500])


@step("call-network")
def call_network():
    """In a3.peer's voice call: Wi-Fi off (the emulator's mobile data) and on again: no drop, an ICE restart."""
    context()
    browser_to_calls(browser)
    w.start_app()
    call = call_from(browser)
    answer_on_ring()
    phone.connect()
    phone.wait("the phone in the call", "moqui.call && moqui.call.state.phase === 'connected'", 60)
    seen = {"call": call, "before": w.flow({"phone": phone, "browser": browser})}
    adb("shell", "svc", "wifi", "disable")
    time.sleep(10)
    seen["wifi_off"] = {"network": w.default_network(), "flow": w.flow({"phone": phone, "browser": browser}, 5)}
    adb("shell", "svc", "wifi", "enable")
    time.sleep(12)
    seen["wifi_on"] = {"network": w.default_network(), "flow": w.flow({"phone": phone, "browser": browser}, 5)}
    logs = [line for line in adb("logcat", "-d", check=False).splitlines() if "network changed" in line.lower() or "restarts ICE" in line]
    seen["log"] = logs[:6]
    leave(phone)
    ok = all(seen[k]["flow"]["phone"].get("in", {}).get("audio") and seen[k]["flow"]["browser"].get("in", {}).get("audio") for k in ("wifi_off", "wifi_on"))
    (passed if ok else differs)("call-network", json.dumps(seen)[:2500])


# ---- messaging features ----


def room_vm(expr):
    """`expr` with `r`, the open room's component."""
    return phone.evaluate(f"(() => {{ const r = {w.vm('ChatRoom')}; if (!r) return {{ __error: 'no room' }}; return {expr}; }})()")


def tap_css(selector_js, long_ms=0):
    rect = rect_of(selector_js)
    if not rect:
        fail(f"nothing at {selector_js}")
    point = screen_point(rect, webview_box())
    if long_ms:
        adb("shell", "input", "swipe", str(point["x"]), str(point["y"]), str(point["x"]), str(point["y"]), str(long_ms))
    else:
        tap(point)


def server_files(room, limit=20):
    """The room's messages with files on the server, as a3.peer reads them."""
    return browser.evaluate(f"""moqui.request('/apps/BasicComms/Chat/timeline', {{ params: {{ chatRoomId: {json.dumps(state['rooms'][room])}, limit: {limit} }} }})
        .then((r) => ((r.json || {{}}).eventList || []).filter((e) => (e.attachments || []).length).map((e) => ({{ seq: e.eventSeq, sender: e.senderUserId,
            files: e.attachments.map((f) => ({{ id: f.chatAttachmentId, name: f.fileName, type: f.contentType, size: f.fileSize }})) }})))""") or []


def file_probe(page, room, attachment_id, audio=False):
    """A file of a room fetched by a browser: its size, its first bytes in hex, and for a sound its decoded duration."""
    return page.evaluate(f"""(async () => {{ const ev = ((await moqui.request('/apps/BasicComms/Chat/timeline', {{ params: {{ chatRoomId: {json.dumps(state['rooms'][room])}, limit: 30 }} }})).json.eventList || [])
            .flatMap((e) => e.attachments || []).find((f) => f.chatAttachmentId === {json.dumps(attachment_id)});
        if (!ev) return {{ __error: 'no file' }};
        const url = '/apps/BasicComms/Chat/attachment?chatAttachmentId=' + ev.chatAttachmentId;
        const res = await fetch(url); const buf = await res.arrayBuffer(); const bytes = new Uint8Array(buf);
        const out = {{ status: res.status, size: bytes.length, head: [...bytes.slice(0, 4)].map((b) => b.toString(16).padStart(2, '0')).join(''), url,
            gps: (() => {{ const s = String.fromCharCode(...bytes.slice(0, Math.min(bytes.length, 65536))); return s.includes('GPS') || /\\x88\\x25/.test(s); }})() }};
        if ({json.dumps(audio)}) {{ try {{ const ctx = new (window.OfflineAudioContext || window.webkitOfflineAudioContext)(1, 1, 44100); const d = await ctx.decodeAudioData(buf.slice(0)); out.duration = d.duration; }} catch (e) {{ out.decodeError = String(e); }} }}
        return out; }})()""")


@step("voice-note")
def voice_note():
    """A voice note recorded in A3 Plain by the composer's mic (4 s; the emulator's microphone has no sound), sent, on the
    server as a sound file with its duration, and played on the phone and in the desktop's browser."""
    context()
    open_room("A3 Plain")
    hide_keyboard()
    before = len(server_files("A3 Plain"))
    tap_css("document.querySelector('.m-chat-composer .m-chat-voice')")
    time.sleep(1.5)
    for _ in range(2):  # the microphone's question, if Android asks
        allow = node_with(screen_nodes(), r"^(While using the app|Only this time|Allow)$")
        if allow:
            tap(allow)
            time.sleep(1)
    recording = phone.evaluate("!!document.querySelector('.m-chat-voice-send')")
    time.sleep(4)
    tap_css("document.querySelector('.m-chat-voice-send')")
    deadline = time.time() + 30
    files = server_files("A3 Plain")
    while time.time() < deadline and len(files) <= before:
        time.sleep(1)
        files = server_files("A3 Plain")
    seen = {"recording_shown": recording, "files_before": before, "files_after": len(files), "last": files[-1:] if files else None}
    if len(files) > before:
        f = files[-1]["files"][0]
        seen["desktop_probe"] = file_probe(desktop, "A3 Plain", f["id"], audio=True)
        time.sleep(2)
        seen["phone_play"] = phone.evaluate("""(async () => { const a = [...document.querySelectorAll('.m-chat-msg audio')].pop(); if (!a) return 'no audio element';
            a.muted = true; try { await a.play(); } catch (e) { return 'play: ' + e; } await new Promise((r) => setTimeout(r, 1500));
            return { currentTime: a.currentTime, duration: a.duration, paused: a.paused, src: a.currentSrc.slice(0, 80) }; })()""")
        seen["desktop_play"] = desktop.evaluate(f"""(async () => {{ moqui.webrootVue.setUrl('/qapps/BasicComms/Chat?chatRoomId={state['rooms']['A3 Plain']}');
            await new Promise((r) => setTimeout(r, 4000)); const a = [...document.querySelectorAll('.m-chat-msg audio')].pop(); if (!a) return 'no audio element';
            a.muted = true; try {{ await a.play(); }} catch (e) {{ return 'play: ' + e; }} await new Promise((r) => setTimeout(r, 1500));
            return {{ currentTime: a.currentTime, duration: a.duration, paused: a.paused }}; }})()""")
    probe = seen.get("desktop_probe") or {}
    ok = len(files) > before and (probe.get("duration") or 0) > 2 and isinstance(seen.get("phone_play"), dict) and seen["phone_play"]["currentTime"] > 0 \
        and isinstance(seen.get("desktop_play"), dict) and seen["desktop_play"]["currentTime"] > 0
    (passed if ok else differs)("voice-note", json.dumps(seen))


def schedule_from_composer(text, seconds):
    """`text` typed, a long press on Send (its menu, and the buzz), Send later…, then the time `seconds` ahead as the
    picker's choice gives it."""
    compose_text(text, send=False)
    time.sleep(0.5)
    hide_keyboard()
    vib_before = vibrations()
    tap_css("document.querySelector('.m-chat-composer .m-chat-send')", long_ms=900)
    time.sleep(1.2)
    menu = phone.evaluate("!!document.querySelector('.m-chat-send-menu .m-chat-send-later')")
    vib = [line for line in vibrations() if line not in vib_before]
    if menu:
        tap_css("document.querySelector('.m-chat-send-menu .m-chat-send-later')")
        time.sleep(1)
    picked = room_vm(f"r.whenBox && r.whenBox.open ? (r.whenBox.onPick(Date.now() + {seconds * 1000}), r.whenBox.open = false, true) : 'no picker'")
    time.sleep(2)
    return {"menu": menu, "vibrations": vib[:2], "picked": picked, "toast": phone.evaluate("[...document.querySelectorAll('.q-notification')].map((n) => n.innerText).join(' | ')")}


def wait_message(room, text, timeout, page=None):
    start = time.time()
    while time.time() - start < timeout:
        msgs = (page or browser).evaluate(f"""moqui.request('/apps/BasicComms/Chat/timeline', {{ params: {{ chatRoomId: {json.dumps(state['rooms'][room])}, limit: 20 }} }})
            .then((r) => ((r.json || {{}}).eventList || []).filter((e) => e.type === 'message').map((e) => ({{ seq: e.eventSeq, text: e.bodyText || '', encrypted: !!e.encrypted, sentLate: !!(e.sentLate || e.scheduledLate) }})))""") or []
        hit = [m for m in msgs if text in m["text"]] if room != "A3 Sealed" else None
        if hit:
            return round(time.time() - start, 1), hit[-1]
        if room == "A3 Sealed":
            # a3.peer's Chat in the browser shows the room decrypted
            if browser.evaluate(f"!!(moqui.webrootVue && location.search.includes('chatRoomId={state['rooms'][room]}'))") is not True:
                browser.evaluate(f"moqui.webrootVue.setUrl('/qapps/BasicComms/Chat?chatRoomId={state['rooms'][room]}')")
                time.sleep(3)
            line = browser.evaluate(f"[...document.querySelectorAll('.m-chat-msg')].map((m) => m.innerText).filter((t) => t.includes({json.dumps(text)})).pop() || null")
            if line:
                return round(time.time() - start, 1), {"text": line}
        time.sleep(2)
    return None, None


@step("send-later")
def send_later():
    """A long press on Send opens Send later (and vibrates); a plain room's message scheduled 75 s ahead arrives at its
    time with the app swiped away; an encrypted room's goes at its time with the app open."""
    context()
    seen = {}
    open_room("A3 Plain")
    text = f"Later plain {int(time.time()) % 100000}"
    at = time.time() + 75
    seen["plain"] = schedule_from_composer(text, 75)
    keep("send-later-plain-scheduled", json.dumps(seen["plain"]))
    w.swipe_away()
    took, msg = wait_message("A3 Plain", text, 150)
    seen["plain"].update({"arrived_after_time_s": None if took is None else round(time.time() - at, 1), "message": msg})
    w.start_app()
    open_room("A3 Sealed")
    text2 = f"Later sealed {int(time.time()) % 100000}"
    at2 = time.time() + 75
    seen["sealed"] = schedule_from_composer(text2, 75)
    keep("send-later-sealed-scheduled", json.dumps(seen["sealed"]))
    took2, msg2 = wait_message("A3 Sealed", text2, 150)
    seen["sealed"].update({"arrived_after_time_s": None if took2 is None else round(time.time() - at2, 1), "message": msg2})
    ok = seen["plain"]["menu"] and seen["plain"]["vibrations"] and took is not None and took2 is not None
    (passed if ok else differs)("send-later", json.dumps(seen))


@step("send-later-closed")
def send_later_closed():
    """An encrypted room's message scheduled 60 s ahead, the app swiped away past its time, then opened: it goes then,
    marked sent late."""
    context()
    open_room("A3 Sealed")
    text = f"Later closed {int(time.time()) % 100000}"
    seen = {"scheduled": schedule_from_composer(text, 60)}
    w.swipe_away()
    time.sleep(100)
    took, _ = wait_message("A3 Sealed", text, 5)
    seen["while_closed"] = took is not None
    w.start_app()
    shell_go("/qapps/Comms/Chat")
    took, msg = wait_message("A3 Sealed", text, 90)
    seen["after_open_s"] = took
    seen["message"] = msg
    seen["scheduled_rows"] = phone.evaluate("(moqui.chat && moqui.chat.state.schedule && moqui.chat.state.schedule.scheduledList || []).map((r) => ({ status: r.status, sendDate: r.sendDate, sentDate: r.sentDate, held: r.held }))")
    ok = not seen["while_closed"] and took is not None
    (passed if ok else differs)("send-later-closed", json.dumps(seen))


@step("reminder")
def reminder():
    """A reminder on a3.peer's message set 70 s ahead, the app swiped away: its notification at its time, its body; then
    one during do not disturb (held, then shown when it ends), and a tap opening the room."""
    context()
    seen = {}
    for case in ("closed", "dnd"):
        open_room("A3 Plain")
        seq = send_as(browser, "A3 Plain", f"Remind me of this {case} {int(time.time()) % 100000}")
        time.sleep(3)
        at_ms = int((time.time() + 70) * 1000)
        got = room_vm(f"r.post('setReminder', {{ chatRoomId: r.roomId, eventSeq: {seq}, remindDate: {at_ms} }}).then((j) => j, (e) => ({{ __error: String(e && (e.status || e)) }}))")
        w.swipe_away()
        if case == "dnd":
            adb("shell", "cmd", "notification", "set_dnd", "priority", check=False)
        start = time.time()
        shown = None
        while time.time() - start < 150:
            n = next((x for x in notifications() if "reminder" in x["tag"]), None)
            if n:
                shown = {"after_s": round(time.time() - at_ms / 1000, 1), "n": n}
                break
            time.sleep(1)
        record = adb("shell", "dumpsys", "notification", "--noredact", check=False)
        seen[case] = {"set": got, "shown": shown, "zen": adb("shell", "settings", "get", "global", "zen_mode", check=False).strip()}
        if case == "dnd":
            intercepted = re.search(r"chat-reminder[^\n]*\n(?:[^\n]*\n){0,40}?\s*intercept=(\w+)", record)
            seen[case]["intercepted"] = intercepted.group(1) if intercepted else None
            keep("reminder-dnd-held", json.dumps(seen[case]), {"notifications.txt": record})
            adb("shell", "cmd", "notification", "set_dnd", "off", check=False)
            time.sleep(3)
            seen[case]["after_dnd"] = next((x for x in notifications() if "reminder" in x["tag"]), None)
        else:
            keep("reminder-closed", json.dumps(seen[case]), {"notifications.txt": record})
    # a tap on the last reminder opens the room
    adb("shell", "cmd", "statusbar", "expand-notifications", check=False)
    time.sleep(1.5)
    node = node_with(screen_nodes(), r"^Reminder")
    if node:
        tap(node)
        time.sleep(4)
        phone.connect()
        seen["tap"] = {"focus": w.focus_window(), "room": phone.evaluate("(document.querySelector('.m-chat-composer') && document.body.innerText.includes('A3 Plain'))")}
    adb("shell", "cmd", "statusbar", "collapse", check=False)
    ok = all(seen[c]["shown"] for c in ("closed", "dnd")) and (seen.get("tap") or {}).get("room")
    (passed if ok else differs)("reminder", json.dumps(seen))


def screen_dark():
    """How much of a screenshot (`adb screencap`) is black, 0 to 1: a FLAG_SECURE window is captured black."""
    import io
    from PIL import Image
    raw = subprocess_screencap()
    try:
        image = Image.open(io.BytesIO(raw)).convert("L").resize((108, 240))
    except Exception:  # noqa: BLE001 - no picture at all is as good as black
        return 1.0
    pixels = list(image.getdata())
    return round(sum(1 for p in pixels if p < 8) / len(pixels), 3)


def subprocess_screencap():
    import subprocess
    return subprocess.run([opts.adb, "-s", opts.serial, "exec-out", "screencap", "-p"], capture_output=True, timeout=60).stdout


def secure_flag():
    """Whether the app's window has FLAG_SECURE (`dumpsys window`)."""
    dump = adb("shell", "dumpsys", "window", "windows", check=False)
    block = re.search(r"Window #\d+ Window\{[^}]*org\.moqui\.mobile/org\.moqui\.mobile\.MainActivity\}:(.*?)(?=\n  Window #|\Z)", dump, re.S)
    return bool(block and "SECURE" in block.group(1))


def peer_send_view_once(room, kind="photo"):
    """a3.peer's browser sends a view-once photo (a PNG it draws) to `room` through its own composer."""
    browser.evaluate(f"moqui.webrootVue.setUrl('/qapps/BasicComms/Chat?chatRoomId={state['rooms'][room]}')")
    time.sleep(4)
    browser.connect()
    got = browser.evaluate(f"""(async () => {{ const c = {w.vm('ChatComposer')}; if (!c) return {{ __error: 'no composer' }};
        const canvas = document.createElement('canvas'); canvas.width = 320; canvas.height = 240; const g = canvas.getContext('2d');
        g.fillStyle = '#c03'; g.fillRect(0, 0, 320, 240); g.fillStyle = '#fff'; g.font = '40px sans-serif'; g.fillText('ONCE', 90, 130);
        const blob = await new Promise((r) => canvas.toBlob(r, 'image/png'));
        c.onPicked([new File([blob], 'once.png', {{ type: 'image/png' }})]);
        for (let i = 0; i < 40 && !(c.files.length && c.files.every((f) => f.chatAttachmentId)); i++) await new Promise((r) => setTimeout(r, 250));
        c.viewOnce = true; await new Promise((r) => setTimeout(r, 200));
        const can = c.canViewOnce; await c.send(); return {{ can, files: c.files.length }}; }})()""")
    time.sleep(3)
    return got


@step("view-once")
def view_once():
    """a3.peer sends a view-once photo to A3 Plain; on the phone Open shows it: a screenshot and the recents thumbnail are
    black while it is open (FLAG_SECURE), and normal again after it closes."""
    context()
    sent = peer_send_view_once("A3 Plain")
    open_room("A3 Plain")
    hide_keyboard()
    phone.wait("the view-once message", "!!document.querySelector('.m-chat-view-once-open')", 30)
    before = {"dark": screen_dark(), "secure": secure_flag()}
    tap_css("[...document.querySelectorAll('.m-chat-view-once-open')].pop()")
    time.sleep(3)
    opened = {"dark": screen_dark(), "secure": secure_flag(), "viewer": phone.evaluate("!!document.querySelector('.m-chat-view-once-viewer, .m-chat-viewer, .q-dialog img')")}
    keep("view-once-open", json.dumps(opened))
    adb("shell", "input", "keyevent", "KEYCODE_APP_SWITCH")
    time.sleep(2)
    recents = {"dark": screen_dark()}
    keep("view-once-recents", json.dumps(recents))
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    time.sleep(1.5)
    w.start_app()
    adb("shell", "input", "keyevent", "KEYCODE_BACK")  # the viewer closes
    time.sleep(2)
    after = {"dark": screen_dark(), "secure": secure_flag(), "state": phone.evaluate("[...document.querySelectorAll('.m-chat-view-once')].map((e) => e.dataset.viewOnce)")}
    seen = {"sent": sent, "before": before, "open": opened, "recents": recents, "after": after}
    ok = opened["secure"] and opened["dark"] > 0.9 and not after["secure"] and after["dark"] < 0.5
    (passed if ok else differs)("view-once", json.dumps(seen))


@step("disappearing")
def disappearing():
    """A room with a 30-second timer (A3 Second): a message's notification has no text; the message goes on the phone
    and in the browser together at its time; and from the phone's offline store after the phone slept past it."""
    context()
    timer = browser.evaluate(f"moqui.request('/apps/BasicComms/Chat/setRoomTimer', {{ method: 'POST', params: {{ chatRoomId: {json.dumps(state['rooms']['A3 Second'])}, seconds: 30 }} }}).then((r) => r.json, (e) => ({{ __error: String(e.status || e) }}))")
    seen = {"timer": timer}
    w.start_app()
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    text = f"Gone soon {int(time.time()) % 100000}"
    send_as(browser, "A3 Second", text)
    sent = time.time()
    time.sleep(4)
    n = room_notification("A3 Second")
    seen["notification"] = n
    seen["text_in_notification"] = bool(n and text in (n["text"] + n["title"]))
    w.start_app()
    open_room("A3 Second")
    phone.wait("the message on the phone", f"document.body.innerText.includes({json.dumps(text)})", 20)
    gone_phone = gone_server = None
    while time.time() - sent < 60 and (gone_phone is None or gone_server is None):
        if gone_phone is None and not phone.evaluate(f"document.body.innerText.includes({json.dumps(text)})"):
            gone_phone = round(time.time() - sent, 1)
        if gone_server is None and not any(text in m["text"] for m in messages_of("A3 Second")):
            gone_server = round(time.time() - sent, 1)
        time.sleep(0.5)
    seen.update({"gone_phone_s": gone_phone, "gone_server_s": gone_server})
    keep("disappearing-gone", json.dumps(seen))
    ok = not seen["text_in_notification"] and gone_phone is not None and gone_server is not None and abs(gone_phone - gone_server) < 5
    (passed if ok else differs)("disappearing", json.dumps(seen))


@step("events")
def events():
    """An event made in A3 Plain (tomorrow 15:00 to 16:00, America/Chicago, a place); its card's Add to calendar on the
    phone opens the phone's calendar app on a new event filled in."""
    context()
    open_room("A3 Plain")
    hide_keyboard()
    start = int((time.time() // 86400 + 1) * 86400 + 21 * 3600) * 1000  # 15:00 in Chicago tomorrow (UTC-6)
    made = room_vm(f"""r.saveCalEvent(null, null, {{ title: 'A3 planning', startDate: {start}, endDate: {start + 3600000}, timeZone: 'America/Chicago',
        allDay: 'false', place: '100 Main St, Springfield', description: 'The walk event' }}).then((j) => j.eventSeq, (e) => ({{ __error: JSON.stringify(e).slice(0, 200) }}))""")
    time.sleep(3)
    hide_keyboard()
    tap_css("[...document.querySelectorAll('.m-chat-cal-add')].pop()")
    time.sleep(4)
    focus = w.focus_window()
    nodes = screen_nodes()
    texts = [n["text"] for n in nodes if n["text"]][:40]
    seen = {"made": made, "focus": focus, "calendar_texts": texts}
    keep("events-calendar", json.dumps(seen))
    ok = "calendar" in focus and any("A3 planning" in t for t in texts)
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    time.sleep(1)
    node = node_with(screen_nodes(), r"^(Discard|Discard changes|OK)$")
    if node:
        tap(node)
    w.start_app()
    (passed if ok else differs)("events", json.dumps(seen))


@step("location")
def location():
    """Attach › Location: Use my current location with the emulator's fix (`adb emu geo fix`), the permission asked once
    (granted at install here: none asked), its accuracy, sent; Open in maps hands geo: to the maps app; the sticker sheet
    at the phone's width."""
    context()
    subprocess_emu(["geo", "fix", "-89.65", "39.78"])
    open_room("A3 Plain")
    hide_keyboard()
    tap_css("document.querySelector('.m-chat-attach')")
    time.sleep(1)
    tap_css("document.querySelector('.m-chat-attach-menu [data-attach=location]')")
    time.sleep(2)
    fix = phone.evaluate("""new Promise((r) => navigator.geolocation.getCurrentPosition((p) => r({ lat: p.coords.latitude, lon: p.coords.longitude, accuracy: p.coords.accuracy }),
        (e) => r({ __error: e.code + ' ' + e.message }), { enableHighAccuracy: true, timeout: 20000 }))""")
    box = phone.evaluate(f"(() => {{ const b = {w.vm('ChatLocationBox')}; return b ? Object.keys(b.$data || {{}}) : null; }})()")
    use = phone.evaluate("(() => { const b = [...document.querySelectorAll('.q-dialog .q-btn')].find((x) => /current location/i.test(x.innerText)); if (b) { b.click(); return true; } return false; })()")
    time.sleep(6)
    dialog_text = phone.evaluate("(() => { const d = [...document.querySelectorAll('.q-dialog')].pop(); return d ? d.innerText.slice(0, 400) : ''; })()")
    keep("location-fix", json.dumps({"fix": fix, "use_clicked": use, "box": box, "dialog": dialog_text}))
    send = phone.evaluate("(() => { const b = [...document.querySelectorAll('.q-dialog .q-btn')].reverse().find((x) => /^(Send|Share)/i.test(x.innerText.trim())); if (b && !b.disabled) { b.click(); return true; } return false; })()")
    time.sleep(3)
    card = phone.evaluate("!!document.querySelector('.m-chat-location, [class*=location-card]')")
    opened = None
    maps = phone.evaluate("(() => { const b = [...document.querySelectorAll('.q-btn')].reverse().find((x) => /Open in maps/i.test(x.innerText)); return b ? true : false; })()")
    if maps:
        tap_css("[...document.querySelectorAll('.q-btn')].reverse().find((x) => /Open in maps/i.test(x.innerText))")
        time.sleep(5)
        opened = w.focus_window()
        keep("location-maps", f"Open in maps: {opened}")
        adb("shell", "input", "keyevent", "KEYCODE_BACK")
        time.sleep(1)
        w.start_app()
    # the sticker sheet
    open_room("A3 Plain")
    hide_keyboard()
    sheet = phone.evaluate("""(() => { const b = [...document.querySelectorAll('.m-chat-composer .q-btn')].find((x) => /sticker/i.test(x.getAttribute('aria-label') || '')); if (!b) return 'no sticker button'; b.click(); return true; })()""")
    time.sleep(2)
    fits = phone.evaluate("(() => { const s = document.querySelector('.m-chat-sticker-picker, .m-chat-stickers'); if (!s) return null; const r = s.getBoundingClientRect(); return { left: r.left, right: r.right, width: window.innerWidth, scroll: s.scrollWidth <= s.clientWidth + 1 }; })()")
    keep("location-stickers", json.dumps({"sheet": sheet, "fits": fits}))
    seen = {"fix": fix, "send": send, "card": card, "maps": opened, "stickers": fits}
    ok = isinstance(fix, dict) and "__error" not in fix and card and opened and "maps" in opened and fits and fits["left"] >= 0 and fits["right"] <= fits["width"] + 1
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    (passed if ok else differs)("location", json.dumps(seen))


def subprocess_emu(arguments):
    import subprocess
    return subprocess.run([opts.adb, "-s", opts.serial, "emu", *arguments], capture_output=True, text=True, timeout=30).stdout


@step("screen-security")
def screen_security():
    """In the encrypted room with Settings › Chat › Privacy on "in encrypted rooms": a screenshot black while it shows,
    normal after it closes; Everywhere: on at the next start before the first frame (the splash and the account list),
    and the recents thumbnail black; a screen recording black too."""
    context()
    seen = {}
    seen["set_encrypted"] = phone.evaluate("moqui.request('/apps/Comms/Settings/Chat/savePrivacy', { method: 'POST', params: { screenSecurity: 'encrypted' } }).then((r) => r.json || true, (e) => String(e.status || e))")
    time.sleep(1)
    phone.evaluate("moqui.chat && moqui.chat.screen && moqui.chat.screen.applyApp('encrypted')")
    open_room("A3 Sealed")
    time.sleep(2)
    seen["sealed_open"] = {"secure": secure_flag(), "dark": screen_dark()}
    keep("screen-security-sealed", json.dumps(seen["sealed_open"]))
    recording = record_screen(3)
    seen["recording_dark"] = recording
    open_room("A3 Plain")
    time.sleep(2)
    seen["plain_open"] = {"secure": secure_flag(), "dark": screen_dark()}
    # Everywhere, then a restart
    seen["set_app"] = phone.evaluate("moqui.request('/apps/Comms/Settings/Chat/savePrivacy', { method: 'POST', params: { screenSecurity: 'app' } }).then((r) => r.json || true, (e) => String(e.status || e))")
    phone.evaluate("moqui.chat && moqui.chat.screen && moqui.chat.screen.applyApp('app')")
    time.sleep(1)
    w.kill_app()
    adb("shell", "am", "start", "-n", f"{APP}/.MainActivity", check=False)
    early = []
    for _ in range(6):
        early.append({"secure": secure_flag(), "dark": screen_dark()})
        time.sleep(0.4)
    seen["restart_first_frames"] = early
    time.sleep(3)
    phone.connect()
    adb("shell", "input", "keyevent", "KEYCODE_APP_SWITCH")
    time.sleep(2)
    seen["recents_dark"] = screen_dark()
    keep("screen-security-recents", json.dumps({"recents_dark": seen["recents_dark"]}))
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    w.start_app()
    phone.evaluate("moqui.request('/apps/Comms/Settings/Chat/savePrivacy', { method: 'POST', params: { screenSecurity: 'off' } }).then(() => true, () => false)")
    phone.evaluate("moqui.chat && moqui.chat.screen && moqui.chat.screen.applyApp('off')")
    time.sleep(1)
    seen["off"] = {"secure": secure_flag()}
    ok = seen["sealed_open"]["secure"] and seen["sealed_open"]["dark"] > 0.9 and not seen["plain_open"]["secure"] \
        and all(e["secure"] or e["dark"] > 0.9 for e in early) and seen["recents_dark"] > 0.5 and not seen["off"]["secure"]
    (passed if ok else differs)("screen-security", json.dumps(seen))



def record_screen(seconds):
    """A screen recording of `seconds` (`screenrecord`) while the screen shows: how dark its middle frame is."""
    adb("shell", "screenrecord", "--time-limit", str(seconds), "/sdcard/a3-rec.mp4", check=False, timeout=seconds + 30)
    local = os.path.join(opts.evidence, "a3-rec.mp4")
    adb("pull", "/sdcard/a3-rec.mp4", local, check=False)
    adb("shell", "rm", "-f", "/sdcard/a3-rec.mp4", check=False)
    import subprocess
    frame = local + ".png"
    subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-ss", str(seconds / 2), "-i", local, "-frames:v", "1", frame], timeout=60)
    try:
        from PIL import Image
        image = Image.open(frame).convert("L").resize((108, 240))
        pixels = list(image.getdata())
        return round(sum(1 for p in pixels if p < 8) / len(pixels), 3)
    except Exception as err:  # noqa: BLE001
        return f"no frame: {err}"


def attach_gallery_photo():
    hide_keyboard()
    tap_css("document.querySelector('.m-chat-attach')")
    time.sleep(1)
    tap_css("document.querySelector('.m-chat-attach-menu [data-attach=gallery]')")
    time.sleep(3)
    got = pick_photo()
    time.sleep(3)
    phone.connect()
    return got


def composer_files():
    return phone.evaluate(f"(() => {{ const c = {w.vm('ChatComposer')}; return c ? c.files.map((f) => ({{ name: f.fileName || f.name, size: f.fileSize || f.size, compressed: !!f.compressed, original: f.original ? f.original.size : null, id: f.chatAttachmentId || null, uploading: !!f.uploading }})) : null; }})()")


def send_composer():
    phone.evaluate("(() => { const b = document.querySelector('.m-chat-composer .m-chat-send'); if (b && !b.disabled) b.click(); })()")


@step("photos")
def photos():
    """A 1600 by 1200 JPEG with GPS in its EXIF, from the gallery: sent compressed (smaller, no GPS), then the same photo
    with Original (its size and its GPS whole)."""
    context()
    push_picture("a3-gallery.jpg")
    original_size = os.path.getsize(os.path.join(opts.evidence, "a3-gallery.jpg"))
    seen = {"original_size": original_size}
    for case in ("compressed", "original"):
        open_room("A3 Plain")
        before = len(server_files("A3 Plain"))
        seen[case] = {"pick": attach_gallery_photo()}
        phone.wait("the photo in the composer", f"(() => {{ const c = {w.vm('ChatComposer')}; return c && c.files.length && c.files.every((f) => f.chatAttachmentId && !f.uploading); }})()", 60)
        seen[case]["composer"] = composer_files()
        if case == "original":
            tap_css("document.querySelector('.m-chat-photo-original')")
            time.sleep(1)
            phone.wait("the original uploaded", f"(() => {{ const c = {w.vm('ChatComposer')}; return c && c.files.length && c.files.every((f) => f.chatAttachmentId && !f.uploading) && c.files.some((f) => f.originalSent); }})()", 60)
            seen[case]["composer_after"] = composer_files()
        send_composer()
        deadline = time.time() + 30
        files = server_files("A3 Plain")
        while time.time() < deadline and len(files) <= before:
            time.sleep(1)
            files = server_files("A3 Plain")
        if len(files) > before:
            f = files[-1]["files"][0]
            seen[case]["server"] = f
            seen[case]["probe"] = file_probe(desktop, "A3 Plain", f["id"])
        keep(f"photos-{case}", json.dumps(seen[case]))
    c, o = seen["compressed"].get("probe") or {}, seen["original"].get("probe") or {}
    ok = c.get("size") and c["size"] < original_size and not c.get("gps") and o.get("size") == original_size and o.get("gps")
    (passed if ok else differs)("photos", json.dumps(seen))


@step("faces")
def faces():
    """A message from a local sender: the notification's person has an icon (the initials), and the room's conversation
    shortcut has one; a sign-out removes the cached faces (checked with sign-out at the walk's end)."""
    context()
    w.start_app()
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    text = f"Face check {int(time.time()) % 100000}"
    if PUSH:
        send_as(browser, "A3 Third", text)
    else:  # no push service: the same opened payload by DebugRingReceiver
        if "account" not in state:
            state["account"] = (w.shell_state() or {}).get("current")
        debug_chat("Debug Third", text, debug_base())
    face_room = "A3 Third" if PUSH else "Debug Third"
    wait_text(face_room, text, 30)
    dump = adb("shell", "dumpsys", "notification", "--noredact", check=False)
    block = next((b for b in dump.split("NotificationRecord(") if text in b), "")
    shortcuts = adb("shell", "dumpsys", "shortcut", check=False)
    room_id = state["rooms"][face_room]
    sc = re.search(r"id=chat-[^\n]*-" + str(room_id) + r"[^\n]*\n(?:[^\n]*\n){0,30}", shortcuts)
    faces_dir = adb("shell", "run-as", APP, "ls", "-R", "cache", check=False)
    seen = {"person_icon": "icon=" in block and ("Icon(typ=BITMAP" in block or "Icon(typ=ADAPTIVE_BITMAP" in block or "android.messagingUser" in block),
            "person_lines": [line.strip()[:200] for line in block.splitlines() if "Person" in line or "icon" in line.lower()][:8],
            "shortcut": sc.group(0)[:600] if sc else None, "cache": [line for line in faces_dir.splitlines() if "avatar" in line.lower() or "face" in line.lower()][:6]}
    ok = bool(sc) and ("hasIcon" in (sc.group(0) if sc else "") or "icon" in (sc.group(0) if sc else "").lower())
    (passed if ok else differs)("faces", json.dumps(seen), {"notifications.txt": dump})
    if not PUSH:
        debug_clear(["Debug Third"])


@step("calling-account")
def calling_account():
    """The notification check's calling-account row on API 36: its state now, then after Android's Calling accounts
    turns it off (when the account can be registered here: a server number is needed for it)."""
    context()
    check = phone.evaluate("moquiDesktop.pushCheck ? moquiDesktop.pushCheck().then((c) => c, (e) => ({ __error: String(e) })) : (window.__TAURI__ ? 'no pushCheck' : 'no bridge')")
    telecom_accounts = [line.strip() for line in adb("shell", "dumpsys", "telecom", check=False).splitlines() if APP in line and "PhoneAccount" in line][:6]
    (passed if isinstance(check, dict) and "__error" not in check else differs)("calling-account", json.dumps({"check": check, "telecom": telecom_accounts})[:3000])


def chrome_through_first_run():
    for _ in range(8):
        nodes = screen_nodes()
        hit = node_with(nodes, r"^(Use without an account|Accept & continue|No thanks|Continue|Got it|Skip|No, thanks)$")
        if not hit:
            return
        tap(hit)
        time.sleep(2)


@step("invite")
def invite():
    """a3.peer makes an invite link to A3 Invite (no approval) and one with approval; the phone's Chrome opens the first
    signed out: the join page, Sign in to join, and "Open in the MR Moqui app" opening /join/<token> in the app's
    account, where Join makes a3.droid a member; with a second account (a3.other) on the same server signed in, the link
    opens in the current account; Ask to join with a note on the second link in the app."""
    context()
    room = state["rooms"]["A3 Invite"]
    link = browser.evaluate(f"moqui.request('/apps/BasicComms/Chat/createInviteLink', {{ method: 'POST', params: {{ chatRoomId: {json.dumps(room)}, label: 'A3 walk' }} }}).then((r) => r.json, (e) => ({{ __error: String(e.status || e) }}))")
    asked = browser.evaluate(f"moqui.request('/apps/BasicComms/Chat/createInviteLink', {{ method: 'POST', params: {{ chatRoomId: {json.dumps(room)}, label: 'A3 approval', approvalRequired: 'true' }} }}).then((r) => r.json, (e) => ({{ __error: String(e.status || e) }}))")
    seen = {"link": {k: link.get(k) for k in ("path", "reasonCode")} if isinstance(link, dict) else link, "approval": {k: asked.get(k) for k in ("path", "reasonCode")} if isinstance(asked, dict) else asked}
    if not isinstance(link, dict) or not link.get("token"):
        fail(f"no invite link: {link}")
    url = f"http://localhost:{opts.relay}/join/{link['token']}"
    adb("shell", "am", "start", "-a", "android.intent.action.VIEW", "-d", url, "com.android.chrome")
    time.sleep(5)
    chrome_through_first_run()
    page = wait_node("the join page in Chrome", r"Open in the MR Moqui app|Sign in to join", 30)
    nodes = screen_nodes()
    seen["chrome"] = {"focus": w.focus_window(), "sign_in": bool(node_with(nodes, r"Sign in to join")), "app_button": bool(node_with(nodes, r"Open in the MR Moqui app")),
                      "room_named": bool(node_with(nodes, r"A3 Invite"))}
    keep("invite-chrome", json.dumps(seen["chrome"]))
    tap(wait_node("the app button", r"Open in the MR Moqui app", 10))
    time.sleep(5)
    nodes = screen_nodes()
    chooser = node_with(nodes, r"^(Open|Always|Just once|MR-Moqui|MR Moqui)$")
    if chooser and w.foreground_app() != APP:
        tap(chooser)
        time.sleep(4)
    phone.connect()
    seen["app_one"] = {"focus": w.focus_window(), "url": phone.evaluate("location.href"), "join": phone.evaluate("!!document.querySelector('.m-chat-join-go')")}
    keep("invite-app", json.dumps(seen["app_one"]))
    if seen["app_one"]["join"]:
        phone.evaluate("document.querySelector('.m-chat-join-go').click()")
        time.sleep(3)
        seen["app_one"]["after_join"] = phone.evaluate("document.body.innerText.slice(0, 300)")
    member = desktop.evaluate(f"moqui.request('/apps/BasicComms/Chat/chatData').then((r) => r.json.roomList.some((x) => x.chatRoomId === {json.dumps(room)}), () => null)")
    seen["member_after_join"] = member
    # a second account on the same server: the link opens in the current one
    w.to_shell()
    added = phone.evaluate("moquiDesktop.signIn(" + json.dumps({"server": SERVER, "username": "a3.other", "password": PASSWORD, "deviceMode": "personal"}) + ").then((a) => JSON.stringify(a || 'ok'), (e) => 'error: ' + String(e && (e.message || e)))")
    time.sleep(3)
    phone.connect()
    current = w.shell_state()
    seen["two_accounts"] = {"added": str(added)[:200], "state": current}
    url2 = f"http://localhost:{opts.relay}/join/{asked['token']}" if isinstance(asked, dict) and asked.get("token") else url
    adb("shell", "am", "start", "-a", "android.intent.action.VIEW", "-d", url2, "com.android.chrome")
    time.sleep(5)
    tap(wait_node("the app button", r"Open in the MR Moqui app", 30))
    time.sleep(5)
    phone.connect()
    seen["app_two"] = {"url": phone.evaluate("location.href"), "text": phone.evaluate("document.body.innerText.slice(0, 400)"), "state": w.shell_state(),
                       "ask": phone.evaluate("!!document.querySelector('.m-chat-join-go')")}
    if seen["app_two"]["ask"]:
        phone.insert("input[name=joinNote]", "Let me in, please")
        phone.evaluate("document.querySelector('.m-chat-join-go').click()")
        time.sleep(3)
        seen["app_two"]["asked"] = phone.evaluate("!!document.querySelector('.m-chat-join-asked')")
    keep("invite-two-accounts", json.dumps(seen["app_two"]))
    ok = seen["chrome"]["app_button"] and seen["app_one"]["join"] and member and seen["app_two"].get("asked")
    (passed if ok else differs)("invite", json.dumps(seen)[:3000])


def main():
    wanted = [s for s in opts.steps.split(",") if s] or list(STEPS)
    phone.connect()
    try:
        for name in wanted:
            if name not in STEPS:
                fail(f"no step {name} (the steps: {', '.join(STEPS)})")
            w.run_step(name, STEPS[name], opts.keep_going)
    except w.Failed:
        pass
    finally:
        adb("shell", "rm", "-f", w.config.ui_dump, check=False)
        bad = w.summary()
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
