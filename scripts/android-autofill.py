#!/usr/bin/env python3
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
"""The autofill service, the share target and the Credential Manager provider on the phone (plans/archive/Autofill-Tools.md
§3.12, §3.13, AT7 and AT8; docs/ui/Mobile-Client.md, Share and autofill), over the app's WebView and Chrome's DevTools sockets and Android's
own UI (uiautomator), as scripts/android-autofill.sh runs it once the server half (mr-boss's acceptance spec
VaultAndroidFixtures: vault.droid with a password and single-use codes) serves and the app is installed with its data
cleared, not started. The test site (crates/moqui-desktop/acceptance/site, the desktop tools walk's) is served here on
127.0.0.1:--site and --site+1, which the phone reaches through `adb reverse` as http://localhost:<port>.

The steps (--steps picks some, in this order):
- lock: the PIN set and a fingerprint enrolled before the app starts (its device memory key is made at its start);
- vault: signs in as vault.droid with a code, opens Commons › Vault, makes the vault key, a shared-key vault and a
  sign-in for the test site's origin (http with match "origin", §3.4) with a TOTP seed, and remembers the key on the
  phone (the app's dialog, the finger), as the autofill's unlock opens the vault from device memory;
- chrome: the app made the autofill service (`settings put secure autofill_service`) and Chrome's Autofill settings
  set to "Autofill using another service", Chrome restarted;
- fill: in Chrome the sign-in page's username tapped, "Sign in with MR Moqui" picked, the vault opened by the finger in
  AutofillActivity, the sign-in picked: the form holds its username and password (read over Chrome's DevTools), and the
  item's one-time code is on the clipboard (pasted into a field the walk adds to the page, compared with the code);
- save-new: on the sign-up page a new password typed and the form sent; the OS's offer to save, Save, AutofillActivity's
  save mode turned (the rotation) while it shows, "New sign-in in <vault>": the item is in the vault (read in the app);
- save-update: on the sign-in page the filled password changed and the form sent; "Update the password of <item>": the
  item's new password is read in the app;
- relock: with the app stopped, a fill opens the vault in the process the OS started for the service; a second fill
  asks nothing; after the power button and the PIN the next fill asks for the finger again, the same process running;
- share-text: a link shared to the app (`am start` SEND, as another app does): the shell's Share to, today's note: the
  note holds it (the server's REST);
- share-image: a PNG in MediaStore shared by its content: address: Share to, Files: the file is in the user's Shared
  folder (the server's REST);
- provider: the app made the preferred Credential Manager service in Settings › Passwords, passkeys & accounts
  (credential_service and credential_service_primary), Chrome started again;
- password-sheet: the page's navigator.credentials.get({password: true}) answered from the provider's sheet;
- passkey: a passkey made on http://localhost through the provider's create sheet (the vault picked, the finger), then a
  sign-in with it through its get sheet, the ES256 assertion verified here as a relying party would;
- desktop-passkey (with --desktop-passkey FILE): a passkey the desktop app made in a web tab in this user's vault signs
  in on the phone (the desktop half is run by hand: the evidence's README);
- app-fill and call-mute are not run: Android's own apps have no sign-in form, and "Add this app" is checked by
  src/autofill_tests.rs; a call needs a second party (scripts/android-comms.sh has the call walks).

Each step keeps its evidence (screen.png, logcat.txt, note.txt) in --evidence/<NN-step>/; the walk goes on after a step
that fails and ends failed, naming each.

    python3 -P android-autofill.py --serial SERIAL --adb ADB --devtools PORT --chrome PORT --port SERVER_PORT \
        --site PORT --evidence DIR [--steps lock,vault,...] [--desktop-passkey FILE] [--codes-used N]
"""
import argparse
import base64
import functools
import hashlib
import hmac
import http.cookiejar
import http.server
import json
import os
import struct
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

import websocket

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import android_walk as w  # noqa: E402
from android_walk import adb, fail, keep, node_with, passed, phone, say, screen_nodes, tap, wait_node  # noqa: E402

args = argparse.ArgumentParser()
args.add_argument("--serial", required=True)
args.add_argument("--adb", required=True)
args.add_argument("--devtools", type=int, required=True, help="the app's DevTools port")
args.add_argument("--chrome", type=int, required=True, help="Chrome's DevTools port")
args.add_argument("--port", type=int, required=True, help="the server's port")
args.add_argument("--site", type=int, required=True, help="the test site's port (and the next one, its other origin)")
args.add_argument("--evidence", required=True)
args.add_argument("--steps", default="")
args.add_argument("--desktop-passkey", default="",
                  help="a JSON file {id, publicKey} of a passkey for localhost the desktop app made in a web tab, in a vault "
                       "of this walk's user (step desktop-passkey: the phone signs in with it)")
args.add_argument("--codes-used", type=int, default=0,
                  help="the fixture's single-use codes an earlier run of some steps used against the same server (a code "
                       "refused counts as a failed sign-in, and enough of them disable the user)")
opts = args.parse_args()
w.setup(opts.adb, opts.serial, opts.evidence, "/sdcard/autofill-walk-ui.xml")
phone.port = opts.devtools

APP = w.APP
CHROME = "com.android.chrome"
DEVICE_SERVER = f"http://localhost:{opts.port}"
HOST_SERVER = f"http://127.0.0.1:{opts.port}"
SITE = f"http://localhost:{opts.site}"
SITE_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../crates/moqui-desktop/acceptance/site")
USERNAME = "vault.droid"
PASSWORD = "Juniper-quartz-47!"
# VaultAndroidFixtures' single-use codes, each good for one sign-in
CODES = ["70320001", "70320002", "70320003", "70320004", "70320005", "70320006", "70320007", "70320008"]
PASSPHRASE = "android autofill walk passphrase 2026"
VAULT_NAME = "Autofill walk"
VAULT_PATH = "/qapps/Commons/Vault"
SEED_SECRET = "JBSWY3DPEHPK3PXP"
SIGN_IN = {"username": "walker", "password": "walk-pass-123"}
# The item's origin has no port: Android's autofill request names a browser's site by its domain and scheme alone
# (ViewNode.getWebDomain, "localhost" for http://localhost:8621), so the app matches http://localhost, port 80; the site
# is served on another port, as adb reverse cannot listen below 1024 on the phone
ITEM_URI = "http://localhost"
ITEM = {"v": 1, "type": "login", "name": "Walk site", "uris": [{"uri": ITEM_URI, "match": "origin"}],
        "fields": {"username": SIGN_IN["username"], "password": SIGN_IN["password"],
                   "totp": f"otpauth://totp/Walk:walker?secret={SEED_SECRET}&issuer=Walk"}}
NEW_SIGN_UP = {"username": "newcomer", "password": "fresh-pass-456"}
UPDATED_PASSWORD = "walk-pass-789"
SESSION = "window.BossVaultSession"
UNLOCK_PROMPT = r"^Open your vault key$"
state = {"codes": opts.codes_used}


# ---- the test site, on two origins (login.html frames the other) ----


class _Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def serve_site():
    handler = functools.partial(_Quiet, directory=os.path.abspath(SITE_DIR))
    for port in (opts.site, opts.site + 1):
        server = http.server.ThreadingHTTPServer(("127.0.0.1", port), handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()


# ---- the one-time code ----


def totp(secret, at=None):
    key = base64.b32decode(secret.upper() + "=" * (-len(secret) % 8))
    counter = int((at or time.time()) // 30)
    digest = hmac.new(key, struct.pack(">Q", counter), hashlib.sha1).digest()
    offset = digest[-1] & 0x0F
    return "%06d" % ((struct.unpack(">I", digest[offset:offset + 4])[0] & 0x7FFFFFFF) % 1000000)


# ---- the server, as a browser signed in as the user reads it ----


def next_code():
    if state["codes"] >= len(CODES):
        fail("no single-use code left (VaultAndroidFixtures)")
    state["codes"] += 1
    return CODES[state["codes"] - 1]


class Browser:
    """A session of the user on the server from this machine (a password and a code, as a browser signs in)."""

    def __init__(self):
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
        self.token = None
        status, answer = self.request("POST", "/rest/login", {"username": USERNAME, "password": PASSWORD, "code": next_code()})
        if status >= 400 or not (isinstance(answer, dict) and answer.get("loggedIn")):
            fail(f"the browser's sign-in as {USERNAME}: {status} {json.dumps(answer)[:300]}")

    def request(self, method, path, body=None):
        request = urllib.request.Request(HOST_SERVER + path, method=method)
        request.add_header("Accept", "application/json")
        data = None
        if body is not None:
            data = json.dumps(body).encode()
            request.add_header("Content-Type", "application/json")
        if self.token and method != "GET":
            request.add_header("X-CSRF-Token", self.token)
        try:
            response = self.opener.open(request, data=data, timeout=30)
            status, text, headers = response.status, response.read().decode(errors="replace"), response.headers
        except urllib.error.HTTPError as err:
            status, text, headers = err.code, err.read().decode(errors="replace"), err.headers
        token = headers.get("X-CSRF-Token") or headers.get("moquiSessionToken")
        if token:
            self.token = token
        try:
            return status, json.loads(text) if text.strip() else {}
        except ValueError:
            return status, {"text": text[:300]}


def browser():
    if "browser" not in state:
        state["browser"] = Browser()
    return state["browser"]


# ---- Chrome, over its DevTools socket ----


class Chrome(w.Page):
    """A tab of Chrome (`localabstract:chrome_devtools_remote`) whose address has `match`."""

    def __init__(self, port):
        super().__init__(port, False)
        self.match = ""

    def connect(self):
        adb("forward", f"tcp:{self.port}", "localabstract:chrome_devtools_remote")
        deadline = time.time() + 30
        page = None
        while time.time() < deadline and page is None:
            try:
                pages = json.load(urllib.request.urlopen(f"http://127.0.0.1:{self.port}/json", timeout=5))
                page = next((p for p in pages if p.get("type") == "page" and self.match in p.get("url", "")), None)
            except OSError:
                page = None
            if page is None:
                time.sleep(0.5)
        if page is None:
            fail(f"no Chrome tab at {self.match}")
        if self.ws is not None:
            try:
                self.ws.close()
            except Exception:  # noqa: BLE001 - gone already
                pass
        self.ws = websocket.create_connection(page["webSocketDebuggerUrl"], timeout=60, suppress_origin=True)


chrome = Chrome(opts.chrome)


def chrome_open(path, ready="!!document.querySelector('form')"):
    """The site's page in Chrome (a VIEW intent, as a link from another app opens it), its tab connected: an address of
    its own (Chrome keeps the walk's earlier tabs, and DevTools lists them all)."""
    state["opened"] = state.get("opened", 0) + 1
    url = f"{SITE}/{path}{'&' if '?' in path else '?'}walk={int(time.time())}-{state['opened']}"
    adb("shell", "am", "start", "-a", "android.intent.action.VIEW", "-d", f"'{url}'", CHROME)
    chrome.match = url
    chrome.connect()
    chrome.wait(f"{url} loaded", f"document.readyState === 'complete' && {ready}", 30)
    time.sleep(1)


def chrome_tap(selector):
    """A tap on the page's element, as a finger does: its box in the page mapped to the screen (Chrome's toolbar above
    the page, the visual viewport's scale)."""
    box = chrome.evaluate(f"""(() => {{ const el = document.querySelector({json.dumps(selector)}); if (!el) return null;
        el.scrollIntoView({{ block: 'center' }}); const r = el.getBoundingClientRect(); const v = visualViewport;
        return {{ x: r.x + r.width / 2 - v.offsetLeft, y: r.y + r.height / 2 - v.offsetTop, w: v.width }}; }})()""")
    if not box:
        fail(f"no {selector} on the page")
    nodes = screen_nodes()
    web = next((n for n in nodes if n["package"] == CHROME and n["desc"] == "Web View"), None)
    bar = next((n for n in nodes if n["package"] == CHROME and n["id"].endswith("id/control_container")), None)
    if not web:
        fail("Chrome's page is not on the screen")
    x1, y1, x2, _ = web["bounds"]
    top = max(y1, bar["bounds"][3] if bar else y1)
    scale = (x2 - x1) / box["w"]
    adb("shell", "input", "tap", str(int(x1 + box["x"] * scale)), str(int(top + box["y"] * scale)))


def form_values(*selectors):
    return chrome.evaluate("(() => ({" + ", ".join(f"{json.dumps(s)}: (document.querySelector({json.dumps(s)}) || {{}}).value"
                                                    for s in selectors) + "}))()")


def hide_keyboard():
    if "mInputShown=true" in adb("shell", "dumpsys", "input_method", check=False):
        adb("shell", "input", "keyevent", "KEYCODE_ESCAPE")
        time.sleep(0.5)


def type_into(selector, text):
    """Text typed into the page's field by the keyboard (a tap, then `input text`), as a person types it."""
    chrome_tap(selector)
    time.sleep(0.8)
    chrome.evaluate(f"(() => {{ const el = document.querySelector({json.dumps(selector)}); el.select && el.select(); return true; }})()")
    adb("shell", "input", "keyevent", "KEYCODE_DEL")
    adb("shell", "input", "text", text)
    time.sleep(0.5)


def submit_form():
    """The form sent as a browser sends it: a navigation to its action (the page's own address), which Chrome reports to
    the autofill framework as the form submitted (the site's forms stop their own submit, the tools walk's way)."""
    chrome.evaluate("(() => { const f = document.querySelector('form'); f.onsubmit = null; f.method = 'get'; "
                    "HTMLFormElement.prototype.submit.call(f); return true; })()")


# ---- the app ----


def finger(finger_id=1):
    adb("emu", "finger", "touch", str(finger_id))
    time.sleep(0.5)
    adb("emu", "finger", "remove", str(finger_id), check=False)


def enrolled():
    import re
    found = re.search(r'"count":(\d+)', adb("shell", "dumpsys", "fingerprint", check=False))
    return int(found.group(1)) if found else 0


def enroll_fingerprint(finger_id):
    """A fingerprint enrolled in Settings, the emulator's sensor touched with `finger_id`; the count checked."""
    before = enrolled()
    # a Settings task left on another screen would be brought to the front instead
    adb("shell", "am", "force-stop", "com.android.settings", check=False)
    adb("shell", "am", "start", "-a", "android.settings.FINGERPRINT_ENROLL")
    deadline = time.time() + 120
    while time.time() < deadline:
        nodes = screen_nodes()
        if node_with(nodes, r"^Fingerprint added$"):
            done = node_with(nodes, r"^done$")
            if done:
                tap(done)
            time.sleep(1)
            if enrolled() != before + 1:
                fail(f"fingerprint {finger_id} enrolled: the service counts {enrolled()}, {before} before")
            return
        if any(n["id"].endswith("password_entry") for n in nodes):
            adb("shell", "input", "text", w.PIN)
            adb("shell", "input", "keyevent", "KEYCODE_ENTER")
            time.sleep(1.5)
            continue
        button = next((node_with(nodes, f"^{word}$") for word in ("I agree", "Agree", "More", "Next", "Start", "OK", "Continue")
                       if node_with(nodes, f"^{word}$")), None)
        if button:
            tap(button)
            time.sleep(1)
            continue
        if node_with(nodes, r"^Do it later$") or node_with(nodes, r"sensor|Lift|finger", package="com.android.settings"):
            for _ in range(4):
                finger(finger_id)
                time.sleep(0.4)
            continue
        time.sleep(1)
    fail(f"fingerprint {finger_id} enrolled in Settings")


def start(name, expression):
    """A page call that may wait on the app's dialog: started, its answer kept in window.__walk[name]."""
    phone.evaluate(
        f"""(() => {{ window.__walk = window.__walk || {{}}; window.__walk[{json.dumps(name)}] = {{ done: false }};
        Promise.resolve().then(() => ({expression})).then(
            (value) => {{ window.__walk[{json.dumps(name)}] = {{ done: true, ok: true, value: value === undefined ? null : value }}; }},
            (err) => {{ window.__walk[{json.dumps(name)}] = {{ done: true, ok: false, error: String((err && err.message) || err) }}; }});
        return true; }})()""")


def outcome(name, timeout):
    return phone.wait(f"the page's {name} answered",
                      f"(() => {{ const w = window.__walk && window.__walk[{json.dumps(name)}]; return w && w.done ? w : null; }})()",
                      timeout)


def open_vault_page():
    """Commons › Vault from the shell (the server's page, a document of its own, which the app lets call its vault)."""
    phone.connect()
    if phone.evaluate("location.pathname.includes('/Commons/Vault') && !!window.BossVaultSession"):
        return
    w.to_shell()
    phone.wait("the shell's bridge", "!!(window.moquiDesktop && moquiDesktop.openRemote)", 60)
    phone.evaluate(f"moquiDesktop.openRemote({json.dumps(VAULT_PATH)}).then(() => 'ok', (err) => 'error: ' + String(err && (err.message || err)))")
    phone.wait("Commons › Vault loaded, its session read",
               f"""(() => {{ const s = {SESSION} && {SESSION}.S; return !!(location.pathname.includes('/Commons/Vault') && window.moquiDesktop
                   && moquiDesktop.vault && s && s.config && s.personal && !s.loading); }})()""", 90)


def answer_dialog(title, button):
    """The app's own vault dialog (VaultConfirm.kt) answered with `button` once it is enabled."""
    wait_node(f"the app's dialog {title!r}", title, 60, package=APP)
    target = phone.wait(f"the dialog's {button} enabled", lambda: node_with(screen_nodes(), f"^{button}$", package=APP, enabled=True), 15)
    tap(target)


def bring_app_back():
    adb("shell", "am", "start", "-n", f"{APP}/.MainActivity")
    phone.wait("the app in front again", lambda: w.foreground_app() == APP or None, 20)


def read_item(name):
    """The vault's items read in the app's Commons › Vault (the key opened from this device by the finger): each item's
    name, username and password, by name."""
    bring_app_back()
    open_vault_page()
    # the app locks the page's key when it leaves the screen, which the page learns at its next call: locked here, then
    # opened from this device
    start("lock", f"{SESSION}.lock({{ forget: false }})")
    outcome("lock", 30)
    start("restore", f"{SESSION}.restoreKey()")
    answer_dialog("Open your vault with the key this phone remembers?", "Open")
    wait_node("the BiometricPrompt", UNLOCK_PROMPT, 30)
    finger(1)
    got = outcome("restore", 60)
    if not got.get("ok"):
        fail(f"the vault opened from this device: {got.get('error')}")
    # each vault of the walk's name (a run of some steps again makes another)
    start(name, f"""(async () => {{ const s = {SESSION}; await s.refreshVaults(); const out = [];
        for (const row of s.S.vaults) {{ const id = row.vaultId;
            try {{ await s.openVault(id); }} catch (err) {{ continue; }}
            const v = s.vault(id); await s.loadItems(v); if (v.name !== {json.dumps(VAULT_NAME)}) continue;
            for (const item of v.items || []) {{ const body = await s.itemBody(id, item.id);
                out.push({{ vaultId: id, itemId: item.id, name: body.name, uris: body.uris || null,
                    username: body.fields && body.fields.username, password: body.fields && body.fields.password }}); }} }}
        return out; }})()""")
    got = outcome(name, 90)
    if not got.get("ok"):
        fail(f"the vault's items read in the app: {got.get('error')}")
    return got["value"]


# ---- the autofill's own screens ----


def autofill_activity_shown():
    return f"{APP}/{APP}.AutofillActivity" in w.focus_window() or "AutofillActivity" in w.focus_window()


def autofill_entry():
    """The username tapped until Android shows the service's entry under it (Chrome just started may not ask the
    first time): the entry."""
    for attempt in range(3):
        if attempt:
            chrome.evaluate("document.activeElement && document.activeElement.blur()")
            hide_keyboard()
            time.sleep(1)
        chrome_tap("#user")
        deadline = time.time() + 8
        while time.time() < deadline:
            entry = node_with(screen_nodes(), r"^Sign in with MR Moqui$", package=APP)
            if entry:
                return entry
            time.sleep(0.5)
    fail("the autofill's entry under the username: no \"Sign in with MR Moqui\" after three taps")


def unlock_in_activity():
    """AutofillActivity's unlock: the BiometricPrompt of the device memory key over it, answered by the finger (none when
    the vault is still open in the app's process)."""
    deadline = time.time() + 30
    while time.time() < deadline:
        nodes = screen_nodes()
        if node_with(nodes, UNLOCK_PROMPT):
            keep("autofill-unlock-prompt", "AutofillActivity: the BiometricPrompt of the device memory key, answered by finger 1")
            finger(1)
            return True
        if node_with(nodes, r"^(Pick a sign-in|Save this sign-in in your vault)", package=APP) and \
                any(n["package"] == APP and n["class"].endswith("Button") for n in nodes):
            return False
        time.sleep(0.5)
    fail("AutofillActivity showed neither the unlock prompt nor its choices")


def rotate(landscape):
    adb("shell", "settings", "put", "system", "accelerometer_rotation", "0")
    adb("shell", "settings", "put", "system", "user_rotation", "1" if landscape else "0")
    time.sleep(2.5)


def choice(what, pattern, timeout=30):
    """A button of AutofillActivity's list, scrolled to when the list runs past the screen (landscape)."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        nodes = screen_nodes()
        found = node_with(nodes, pattern, package=APP)
        if found:
            return found
        buttons = [n for n in nodes if n["package"] == APP and n["class"].endswith("Button")]
        if buttons:
            x, top, bottom = buttons[0]["x"], buttons[0]["y"], buttons[-1]["y"]
            adb("shell", "input", "swipe", str(x), str(bottom), str(x), str(top), "400")
        time.sleep(0.8)
    fail(f"{what}: no {pattern!r} in AutofillActivity in {timeout} s")


def save_prompt():
    """The OS's offer to save (the autofill save UI, Android's own): its title and its Save (or Update) button."""
    deadline = time.time() + 30
    while time.time() < deadline:
        nodes = screen_nodes()
        yes = next((n for n in nodes if n["id"] == "android:id/autofill_save_yes"), None)
        if yes:
            title = next((n["text"] for n in nodes if n["id"] == "android:id/autofill_save_title"), "")
            return yes, title
        time.sleep(0.5)
    fail("the OS's offer to save the sign-in: none on the screen in 30 s")


# ---- the steps ----


def step_lock():
    # Settings' PIN entry is a password field the app's autofill service would offer to fill, its popup taking the
    # keys the walk types: the service is set again in the chrome step
    adb("shell", "settings", "delete", "secure", "autofill_service", check=False)
    adb("shell", "locksettings", "clear", "--old", w.PIN, check=False)
    adb("shell", "locksettings", "set-pin", w.PIN)
    adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
    enroll_fingerprint(1)
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    passed("lock-and-fingerprint", f"PIN {w.PIN} set, fingerprint 1 enrolled in Settings by the emulator's sensor")


def step_vault():
    w.start_app()
    phone.wait("the shell's bridge", "!!(window.moquiDesktop && moquiDesktop.signIn && document.querySelector('.m-shell-sign-in, .q-layout'))", 60)
    signed = phone.evaluate(
        "moquiDesktop.signIn(" + json.dumps({"server": DEVICE_SERVER, "username": USERNAME, "password": PASSWORD,
                                            "code": next_code(), "deviceMode": "personal"})
        + ").then((answer) => JSON.stringify(answer || 'ok'), (err) => 'error: ' + String(err && (err.message || err)))")
    if str(signed).startswith("error") or '"code"' in str(signed):
        fail(f"sign-in as {USERNAME} at {DEVICE_SERVER} with a code: {signed}")
    open_vault_page()
    start("setup", f"""(async () => {{ const s = {SESSION}; await s.strongReady();
        if (!s.S.personal.hasKey) {{ await s.makeKey({json.dumps(PASSPHRASE)}); await s.saveKey(); }}
        else if (!s.S.unlocked) await s.unlock({json.dumps(PASSPHRASE)});
        const id = await s.makeVault({json.dumps(VAULT_NAME)}, 'VlSharedKey'); await s.refreshVaults(); await s.openVault(id);
        const item = await s.saveItem(id, null, {json.dumps(ITEM)}); await s.loadItems(s.vault(id));
        await s.refreshMemory(); return {{ id, item, memory: s.S.memory }}; }})()""")
    made = outcome("setup", 120)
    if not made.get("ok"):
        fail(f"the vault key, a vault and the site's sign-in made: {made.get('error')}")
    state["vaultId"], state["itemId"] = made["value"]["id"], made["value"]["item"]
    start("remember", f"{SESSION}.rememberKey(60)")
    answer_dialog("Remember your vault key on this phone?", "Remember")
    wait_node("the BiometricPrompt", UNLOCK_PROMPT, 30)
    finger(1)
    remembered = outcome("remember", 60)
    if not remembered.get("ok"):
        fail(f"the key remembered on the phone: {remembered.get('error')}")
    passed("vault", f"signed in as {USERNAME}; vault {VAULT_NAME!r} ({state['vaultId']}) with {ITEM['name']!r} for {ITEM_URI} "
           f"(match origin, a TOTP seed); the key remembered on the phone until {remembered['value'].get('until')}")


def step_chrome():
    service = f"{APP}/.MoquiAutofillService"
    adb("shell", "settings", "put", "secure", "autofill_service", service)
    if service not in adb("shell", "dumpsys", "autofill", check=False).replace(f"{APP}/{APP}.", f"{APP}/."):
        fail(f"Android's autofill service is {service} (dumpsys autofill)")
    adb("shell", "am", "force-stop", CHROME)
    adb("shell", "am", "start", "-n", f"{CHROME}/com.google.android.apps.chrome.Main")
    time.sleep(3)
    for prompt in (r"^No thanks$", r"^Not now$"):
        found = node_with(screen_nodes(), prompt, package=CHROME)
        if found:
            tap(found)
            time.sleep(1)
    tap(wait_node("Chrome's menu", r"^Customize and control Google Chrome$", 15))
    time.sleep(1)
    adb("shell", "input", "swipe", "743", "2000", "743", "800", "300")
    time.sleep(1)
    tap(wait_node("Chrome's Settings", r"^Settings$", 15, package=CHROME))
    time.sleep(1.5)
    tap(wait_node("Autofill and passwords", r"^Autofill and passwords$", 15, package=CHROME))
    time.sleep(1.5)
    tap(wait_node("Autofill settings", r"^Autofill settings$", 15, package=CHROME))
    time.sleep(2)
    another = wait_node("Autofill using another service", r"^Autofill using another service$", 15, package=CHROME)
    if not another["enabled"]:
        fail("Chrome's \"Autofill using another service\" is not enabled (Android's autofill service not taken)")
    tap(another)
    time.sleep(1.5)
    restart = node_with(screen_nodes(), r"^Restart Chrome$", package=CHROME)
    note = "Chrome: Settings › Autofill and passwords › Autofill settings › Autofill using another service"
    if restart:
        tap(restart)
        note += " › Restart Chrome"
        time.sleep(5)
    else:
        note += " (already chosen: no restart asked)"
    for prompt in (r"^Not now$", r"^No thanks$"):
        found = node_with(screen_nodes(), prompt, package=CHROME)
        if found:
            tap(found)
            time.sleep(1)
    passed("chrome-autofill-service", f"{service} set as Android's autofill service; {note}")


def step_fill():
    # the app's process ended: the OS starts it for the autofill service alone, with no app screen (whose start set the
    # device memory keys, so the unlock once said device memory did not open the vault)
    adb("shell", "am", "force-stop", APP)
    chrome_open("login.html")
    clip_before = totp(SEED_SECRET)
    entry = autofill_entry()
    keep("fill-entry", "the username tapped in Chrome: Android shows the service's one entry, \"Sign in with MR Moqui\"")
    tap(entry)
    wait_node("AutofillActivity", r"^(Pick a sign-in|Open your vault key)", 30)
    prompted = unlock_in_activity()
    pick = wait_node("the site's sign-in in AutofillActivity", r"^Walk site · walker$", 30, package=APP)
    title = node_with(screen_nodes(), r"^Pick a sign-in", package=APP)
    keep("fill-pick", f"AutofillActivity after the unlock (prompt {'shown' if prompted else 'not needed'}): "
         f"{title['text'] if title else '?'!r}, {pick['text']!r}")
    tap(pick)
    filled = chrome.wait("the form filled", lambda: (lambda v: v if v and v.get("#user") and v.get("#pass") else None)(
        form_values("#user", "#pass")), 20)
    if filled != {"#user": SIGN_IN["username"], "#pass": SIGN_IN["password"]}:
        fail(f"the form holds the item's username and password: {filled}")
    # the code on the clipboard: pasted into a field added to the page (the clipboard is the app in front's to read)
    chrome.evaluate("(() => { const i = document.createElement('input'); i.id = 'walk-code'; i.style.cssText = 'display:block;width:300px';"
                    " document.body.prepend(i); return true; })()")
    hide_keyboard()
    chrome_tap("#walk-code")
    time.sleep(0.8)
    adb("shell", "input", "keyevent", "KEYCODE_PASTE")
    time.sleep(1)
    pasted = (form_values("#walk-code") or {}).get("#walk-code")
    codes = {clip_before, totp(SEED_SECRET), totp(SEED_SECRET, time.time() - 30)}
    if pasted not in codes:
        fail(f"the item's one-time code is on the clipboard: pasted {pasted!r}, the codes {sorted(codes)}")
    passed("fill", f"the app stopped; Chrome's sign-in form at {SITE}: \"Sign in with MR Moqui\", the unlock "
           f"({'BiometricPrompt, finger 1' if prompted else 'the vault already open'}), \"Walk site · walker\": the form holds "
           f"{filled}; the clipboard's code {pasted} is the item's TOTP code")


def fill_once(path):
    """A fill on the site's sign-in page: the entry, the unlock when the vault is locked (whether it asked), the pick,
    the form filled."""
    chrome_open(path)
    tap(autofill_entry())
    prompted = unlock_in_activity()
    tap(wait_node("the site's sign-in", r"^Walk site · walker$", 30, package=APP))
    chrome.wait("the form filled", lambda: (form_values("#pass") or {}).get("#pass") or None, 20)
    return prompted


def step_relock():
    """The vault opened in a process the OS started for the autofill alone locks with the phone's lock: filled once
    (the finger), the power button and the PIN, then the next fill asks again, the same process still running."""
    adb("shell", "am", "force-stop", APP)
    first = fill_once("login.html?relock=1")
    pid = w.app_pid()
    again = fill_once("login.html?relock=2")
    if not first or again:
        fail(f"the first fill asks for the unlock and a second one at once does not (asked: {first}, {again})")
    adb("shell", "input", "keyevent", "KEYCODE_POWER")
    time.sleep(3)
    keep("relock-screen-off", f"filled from the service's process {pid}; the power button pressed")
    w.unlock_phone()
    phone.wait("Chrome in front after the PIN", lambda: w.foreground_app() == CHROME or None, 20)
    after = fill_once("login.html?relock=3")
    if not after or w.app_pid() != pid:
        fail(f"after the phone's lock the fill asks for the unlock again, in the same process (asked: {after}, process "
             f"{pid} then {w.app_pid()})")
    passed("relock", f"the app stopped; a fill opened the vault in the service's process {pid} (the finger), a second one "
           "filled with no prompt; the power button and the PIN; the next fill asked for the finger again, the same process")


def save_mode(wanted, rotate_once=False):
    """The OS's offer, Save, and AutofillActivity's save mode answered with `wanted` (the rotation first, once)."""
    offer, title = save_prompt()
    keep("save-offer", f"the form sent: Android's offer {title!r}, {offer['text']!r}")
    tap(offer)
    wait_node("AutofillActivity's save mode", r"^(Save this sign-in in your vault|Open your vault key)", 30)
    prompted = unlock_in_activity()
    choice("the save mode's choices", r"^Not now$")
    names = [n["text"] for n in screen_nodes() if n["package"] == APP and n["class"].endswith("EditText")]
    target = choice(f"the save mode's {wanted!r}", wanted)
    note = f"AutofillActivity's save mode (prompt {'shown' if prompted else 'not needed'})"
    if rotate_once:
        rotate(True)
        target = choice(f"the save mode's {wanted!r} after the rotation", wanted)
        keep("save-rotated", "the save mode turned to landscape while it shows: its choices again")
        note += ", turned to landscape and shown again"
    tap(target)
    gone = phone.wait("AutofillActivity done (the save made)", lambda: (not autofill_activity_shown()) or None, 30)
    if rotate_once:
        rotate(False)
    return f"the OS's offer {title!r}, {offer['text']}; {note}; its fields {names}; {target['text']!r} tapped; done {bool(gone)}"


def step_save_new():
    chrome_open("signup.html")
    type_into("#pass1", NEW_SIGN_UP["password"])
    type_into("#pass2", NEW_SIGN_UP["password"])
    values = form_values("#user", "#pass1", "#pass2")
    hide_keyboard()
    submit_form()
    how = save_mode(f"^New sign-in in {VAULT_NAME}$", rotate_once=True)
    items = read_item("saved-new")
    found = [i for i in items if i["username"] == NEW_SIGN_UP["username"] and i["password"] == NEW_SIGN_UP["password"]]
    if not found:
        fail(f"the vault holds a new sign-in for {NEW_SIGN_UP['username']} with the typed password: {json.dumps(items)[:600]}")
    passed("save-new", f"signup.html {values['#user']!r} with a new password, sent; {how}; the vault holds "
           f"{found[0]['name']!r} {found[0]['username']!r} for {found[0]['uris']} with the typed password")


def step_save_update():
    chrome_open("login.html?update=1")
    tap(autofill_entry())
    unlock_in_activity()
    tap(wait_node("the site's sign-in", r"^Walk site · walker$", 30, package=APP))
    chrome.wait("the form filled", lambda: (form_values("#pass") or {}).get("#pass") or None, 20)
    type_into("#pass", UPDATED_PASSWORD)
    values = form_values("#user", "#pass")
    if values != {"#user": SIGN_IN["username"], "#pass": UPDATED_PASSWORD}:
        fail(f"the filled form with the password changed: {values}")
    hide_keyboard()
    submit_form()
    how = save_mode(r"^Update the password of Walk site · walker$")
    items = read_item("saved-update")
    found = [i for i in items if i["name"] == ITEM["name"] and i["username"] == SIGN_IN["username"]
             and i["password"] == UPDATED_PASSWORD]
    if not found:
        fail(f"the item's password is the new one: {json.dumps(items)[:600]}")
    passed("save-update", f"login.html filled, its password changed and sent; {how}; {ITEM['name']!r} now has the new password "
           f"({len(items)} items in the vault)")


# Share to's choices, by their classes (Root.qvue)
SHARE_ITEMS = {"Files": ".m-shell-share-files", "Today's note": ".m-shell-share-note"}


def share_to(button, expect):
    """The shell's Share to dialog of the share that holds `expect`, answered with `button` (its words)."""
    if not w.app_pid():
        w.start_app()
    phone.connect()
    w.to_shell()
    find = f"""[...document.querySelectorAll('.q-dialog')].find((x) => /Share to/.test(x.innerText) && x.innerText.includes({json.dumps(expect)}))"""
    dialog = phone.wait(f"the shell's Share to with {expect!r}", f"(() => {{ const d = {find}; return d ? d.innerText.replace(/\\s+/g, ' ').slice(0, 400) : null; }})()", 30)
    keep(f"share-to-{button.split()[0].lower()}", f"the shell's Share to: {dialog!r}")
    clicked = phone.evaluate(f"""(() => {{ const d = {find};
        const b = d && d.querySelector({json.dumps(SHARE_ITEMS[button])});
        if (!b) return null; b.click(); return b.innerText.trim(); }})()""")
    if not clicked:
        fail(f"Share to offers {button!r}: {dialog!r}")
    return dialog


def notes():
    return phone.evaluate("[...document.querySelectorAll('.q-notification')].map((n) => n.innerText.trim())") or []


def step_share_text():
    link = f"https://example.com/autofill-walk/{int(time.time())}"
    text = f"Walk link {link}"
    adb("shell", "am", "start", "-a", "android.intent.action.SEND", "-t", "text/plain", "--es", "android.intent.extra.TEXT",
        f"'{text}'", "--es", "android.intent.extra.SUBJECT", "'Autofill walk'", "-n", f"{APP}/.MainActivity")
    time.sleep(2)
    dialog = share_to("Today's note", link)
    seen = phone.wait("Kept in today's note", lambda: next((n for n in notes() if "today's note" in n), None), 30)
    # the page the user changed last (today's note), read as Commons › Notes reads it
    status, recent = browser().request("GET", "/rest/s1/moqui/wiki/capture/recent?limit=1")
    last = ((recent or {}).get("pageList") or [{}])[0]
    status2, page = browser().request("GET", "/apps/Commons/Notes/note?wikiPageId=" + urllib.parse.quote(str(last.get("wikiPageId"))))
    if status >= 400 or status2 >= 400 or link not in json.dumps(page):
        fail(f"today's note holds the link: recent {status} {json.dumps(last)[:200]}; the note {status2} {json.dumps(page)[:400]}")
    passed("share-text", f"SEND text/plain to the app: Share to {dialog[:120]!r}; today's note: {seen!r}; the server's note "
           f"{last.get('wikiSpaceId')}/{last.get('pagePath')} holds {link}")


PNG_NAME = "autofill-walk-share.png"


def png_bytes():
    import zlib
    raw = b"".join(b"\x00" + bytes([200, 40, 40]) * 16 for _ in range(16))
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)  # noqa: E731
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 16, 16, 8, 2, 0, 0, 0)) + \
        chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


def step_share_image():
    local = os.path.join(opts.evidence, PNG_NAME)
    with open(local, "wb") as out:
        out.write(png_bytes())
    device = f"/sdcard/Pictures/{PNG_NAME}"
    adb("push", local, device)
    os.remove(local)
    # shared as a person shares it: the Files app's share sheet, whose address (its documents provider's content:) it
    # grants to the app it picks. A file: address is refused by design (ShareRules), and `am start
    # --grant-read-uri-permission` from adb cannot grant MediaStore's (the app's read fails with a SecurityException).
    adb("shell", "am", "start", "-a", "android.intent.action.VIEW", "-t", "vnd.android.document/directory", "-d",
        "content://com.android.externalstorage.documents/document/primary%3APictures")
    item = wait_node("the PNG in the Files app's Pictures", "^" + PNG_NAME.replace(".", r"\.") + "$", 30)
    adb("shell", "input", "swipe", str(item["x"]), str(item["y"]), str(item["x"]), str(item["y"]), "1200")
    tap(wait_node("the Files app's Share", r"^Share$", 15))
    target = wait_node("the app in the share sheet", r"^MR[- ]Moqui$", 20)
    keep("share-sheet", f"the Files app's share sheet for {PNG_NAME}: {target['text']!r} picked")
    tap(target)
    dialog = share_to("Files", PNG_NAME)
    # the shell says "Sending the shared files", then what came of it (kept, or each file's error with Retry)
    seen = phone.wait("what came of the files sent", lambda: next((n for n in notes() if "Kept in your Files" in n or PNG_NAME in n), None), 60)
    if "Kept in your Files" not in seen:
        fail(f"the shared PNG kept in Files: {seen!r}")
    # the user's Files, as Commons › Files reads them: the personal drive's Shared folder
    status, data = browser().request("GET", "/apps/Commons/Files/filesData")
    drive = (data or {}).get("personalDriveId")
    status2, folder = browser().request("GET", "/apps/Commons/Files/folder?driveId=" + urllib.parse.quote(str(drive)) + "&path=Shared")
    names = [str(r.get("name")) for r in (folder or {}).get("fileList") or [] if isinstance(r, dict)]
    if not any(PNG_NAME.split(".")[0] in n for n in names):
        fail(f"the PNG in the user's Files, Shared: drives {status} {json.dumps(data)[:200]}; folder {status2} {json.dumps(folder)[:400]}")
    adb("shell", "rm", "-f", device, check=False)
    passed("share-image", f"{PNG_NAME} shared from the Files app's share sheet to {target['text']}: Share to {dialog[:120]!r}; "
           f"Files: {seen!r}; the user's Shared folder holds {[n for n in names if 'autofill' in n]}")


# ---- the Credential Manager provider (§3.12, §3.13) ----

GMS = "com.google.android.gms"
PROVIDER = f"{APP}/{APP}.MoquiCredentialProviderService"


def page_button(label, js):
    """A button put on Chrome's page that runs `js`, tapped as a finger does (a WebAuthn or credential call wants the
    person's gesture)."""
    chrome.evaluate(f"""(() => {{ const b = document.createElement('button'); b.id = 'walk-{label}'; b.textContent = {json.dumps(label)};
        b.style.cssText = 'display:block;font-size:40px;margin:20px'; b.onclick = () => {{ {js} }}; document.body.prepend(b); return true; }})()""")
    hide_keyboard()
    chrome_tap(f"#walk-{label}")


def credential_sheets(what, done, vault=VAULT_NAME, pick=r"^walker$", timeout=60):
    """The OS's credential sheet (Play services' Credential Manager screens) and the provider's own screens answered
    until `done()` (a page value) is there: the provider's Unlock, else Continue, else the entry `pick` in a sheet that
    lists more than one; the vault picked; the BiometricPrompt by the finger.
    What was seen, in order."""
    seen = []
    deadline = time.time() + timeout
    while time.time() < deadline:
        value = done()
        if value:
            return value, seen
        nodes = screen_nodes()
        sheet = [n["text"] for n in nodes if n["package"] == GMS and n["text"]]
        unlock = node_with(nodes, r"^Unlock your MR Moqui vault$", package=GMS)
        target = unlock or node_with(nodes, r"^Continue$", package=GMS) or node_with(nodes, pick, package=GMS)
        if sheet and target:
            seen.append("sheet: " + " | ".join(sheet[:6]))
            keep(f"{what}-sheet", "the OS's sheet: " + " | ".join(sheet))
            # the provider's Unlock action is the entry itself (Continue goes to the sheet's other options)
            tap(target)
        elif node_with(nodes, r"^(Open your vault key|Use your passkey)$"):
            seen.append("prompt: " + node_with(nodes, r"^(Open your vault key|Use your passkey)$")["text"])
            finger(1)
        elif node_with(nodes, r"^Save it in which vault\?$", package=APP) and node_with(nodes, f"^{vault}$", package=APP):
            seen.append(f"the provider asks which vault: {vault}")
            keep(f"{what}-vault", "the provider's CredentialActivity: Save it in which vault?")
            tap(node_with(nodes, f"^{vault}$", package=APP))
        time.sleep(1)
    fail(f"{what}: the page had no answer in {timeout} s (seen: {seen})")


def step_provider():
    """P1: the app made the preferred Credential Manager service, as a person does it in Settings › Passwords, passkeys
    & accounts › Preferred service › Change."""
    before = adb("shell", "settings", "get", "secure", "credential_service_primary").strip()
    adb("shell", "am", "force-stop", "com.android.settings", check=False)
    adb("shell", "am", "start", "-a", "android.settings.CREDENTIAL_PROVIDER", "-d", f"package:{APP}")
    wait_node("Settings › Passwords, passkeys & accounts", r"^Preferred service$", 20, package="com.android.settings")
    if PROVIDER not in before:
        tap(wait_node("Preferred service's Change", r"^Change$", 15, package="com.android.settings"))
        tap(wait_node("MR Moqui vault among the services", r"^MR Moqui vault$", 15, package="com.android.settings"))
        tap(wait_node("the change confirmed", r"^Change$", 15, package="com.android.settings"))
        time.sleep(2)
    keys = {k: adb("shell", "settings", "get", "secure", k).strip() for k in ("credential_service", "credential_service_primary", "autofill_service")}
    if PROVIDER not in keys["credential_service_primary"] or PROVIDER not in keys["credential_service"]:
        fail(f"the app the preferred credential service: {keys}")
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    # Chrome reads the providers at its start
    adb("shell", "am", "force-stop", CHROME)
    how = "already the preferred service" if PROVIDER in before else "Preferred service › Change › MR Moqui vault › Change"
    passed("provider", f"Settings › Passwords, passkeys & accounts: {how} (before: {before}); the secure settings now {keys}")


def step_password_sheet():
    """P2: a password through the provider sheet: the page's navigator.credentials.get({password: true})."""
    chrome_open("login.html")
    page_button("password", "window.__pw = null; navigator.credentials.get({ password: true, mediation: 'required' }).then("
                "(c) => { window.__pw = c ? { type: c.type, id: c.id, password: c.password } : { none: true }; }, "
                "(e) => { window.__pw = { error: e.name + ': ' + e.message }; })")
    got, seen = credential_sheets("password", lambda: chrome.evaluate("window.__pw"))
    if got != {"type": "password", "id": SIGN_IN["username"], "password": got.get("password")} or got.get("password") not in (SIGN_IN["password"], UPDATED_PASSWORD):
        fail(f"the page got the site's sign-in as a PasswordCredential: {got} (seen: {seen})")
    passed("password-sheet", f"navigator.credentials.get({{password: true}}) in Chrome: {seen}; the page has a PasswordCredential "
           f"{got['id']!r} with the item's password")


# the page's create asks for a discoverable credential (a passkey): Chrome hands that to Credential Manager, while the
# site's own makeKey (residentKey left "discouraged") goes to Play services' security key and phone sheet
MAKE_PASSKEY = """window.__made = null; navigator.credentials.create({ publicKey: { rp: { id: location.hostname, name: 'Walk' },
    user: { id: new TextEncoder().encode('walker-1'), name: 'walker', displayName: 'Walk Er' }, challenge: fromB64(window.challenge),
    pubKeyCredParams: [{ type: 'public-key', alg: -7 }], authenticatorSelection: { residentKey: 'required', userVerification: 'preferred' } } })
  .then((c) => { window.__made = { id: c.id, rawId: b64(c.rawId), clientDataJSON: b64(c.response.clientDataJSON),
      attestationObject: b64(c.response.attestationObject), publicKey: b64(c.response.getPublicKey()),
      algorithm: c.response.getPublicKeyAlgorithm(), isCredential: c instanceof PublicKeyCredential }; },
    (e) => { window.__made = { error: e.name + ': ' + e.message }; })"""


def b64d(text):
    return base64.urlsafe_b64decode(text + "=" * (-len(text) % 4))


def verify_assertion(used, public_key):
    """The assertion checked as a relying party checks it: ES256 by `public_key` (SPKI, base64url) over the
    authenticator data and the client data's hash; localhost's rpIdHash, the user present, a get by the page's origin."""
    from cryptography.hazmat.primitives import hashes, serialization
    from cryptography.hazmat.primitives.asymmetric import ec
    auth_data, client_data = b64d(used["authenticatorData"]), b64d(used["clientDataJSON"])
    try:
        serialization.load_der_public_key(b64d(public_key)).verify(
            b64d(used["signature"]), auth_data + hashlib.sha256(client_data).digest(), ec.ECDSA(hashes.SHA256()))
    except Exception as err:  # noqa: BLE001 - the verification's failure is the check's
        fail(f"the assertion verifies with the credential's public key: {err!r}")
    get_data = json.loads(client_data)
    flags = auth_data[32]
    if auth_data[:32] != hashlib.sha256(b"localhost").digest() or flags & 0x01 != 0x01 or get_data.get("type") != "webauthn.get" \
            or get_data.get("origin") != SITE or used.get("userHandle") != base64.urlsafe_b64encode(b"walker-1").decode().rstrip("="):
        fail(f"the assertion names localhost, the user present, a get by {SITE}, walker-1: flags {flags:#x}, {get_data}, "
             f"userHandle {used.get('userHandle')}")
    return f"the signature verifies with its public key; rpIdHash localhost, flags {flags:#x} (UV {'set' if flags & 0x04 else 'not set'}), " \
        f"client data {get_data.get('type')} from {get_data.get('origin')}"


def step_desktop_passkey():
    """P4, AT8's goal: a passkey the desktop app made in a web tab (its vault the same user's) signs in on the phone's
    Chrome through the provider."""
    if not opts.desktop_passkey:
        w.results.append(("desktop-passkey", "not run", "no --desktop-passkey: the desktop half is run by hand (README)"))
        return
    with open(opts.desktop_passkey) as given:
        made = json.load(given)
    chrome_open("passkey.html", "typeof window.useKey === 'function'")
    page_button("use", f"window.useKey({json.dumps(made['id'])})")
    used, seen = credential_sheets("desktop-passkey", lambda: chrome.evaluate("window.__used"))
    if used.get("error") or used.get("id") != made["id"]:
        fail(f"signed in with the desktop's passkey: {used} (seen: {seen})")
    passed("desktop-passkey", f"the desktop's passkey {made['id']} for {made.get('origin')}: get on the phone: {seen}; "
           + verify_assertion(used, made["publicKey"]))


def step_passkey():
    """P3: a passkey made through the provider's create sheet on http://localhost, then a sign-in with it through its get
    sheet, the assertion verified here as a relying party would (ES256 over the authenticator data and the client
    data's hash, the credential's public key)."""
    chrome_open("passkey.html", "typeof window.useKey === 'function'")
    challenge = chrome.evaluate("window.challenge")
    page_button("make", MAKE_PASSKEY)
    made, seen_make = credential_sheets("passkey-create", lambda: chrome.evaluate("window.__made"))
    if not made.get("id") or made.get("algorithm") != -7 or not made.get("isCredential"):
        fail(f"the page has an ES256 credential: {made} (seen: {seen_make})")
    create_data = json.loads(b64d(made["clientDataJSON"]))
    if create_data.get("type") != "webauthn.create" or create_data.get("origin") != SITE or create_data.get("challenge") != challenge:
        fail(f"the create's client data names the page's origin and challenge: {create_data}")
    page_button("use", f"window.useKey({json.dumps(made['id'])})")
    used, seen_use = credential_sheets("passkey-get", lambda: chrome.evaluate("window.__used"))
    if used.get("error") or used.get("id") != made["id"]:
        fail(f"signed in with the passkey: {used} (seen: {seen_use})")
    verified = verify_assertion(used, made["publicKey"])
    passed("passkey", f"create on {SITE}/passkey.html: {seen_make}; ES256 credential {made['id'][:16]}…; get: {seen_use}; "
           + verified)


STEPS = [
    ("lock", step_lock), ("vault", step_vault), ("chrome", step_chrome), ("fill", step_fill), ("save-new", step_save_new),
    ("save-update", step_save_update), ("relock", step_relock), ("share-text", step_share_text), ("share-image", step_share_image),
    ("provider", step_provider), ("password-sheet", step_password_sheet), ("passkey", step_passkey),
    ("desktop-passkey", step_desktop_passkey),
]

serve_site()
chosen = [s for s in opts.steps.split(",") if s] or [name for name, _ in STEPS]
unknown = set(chosen) - {name for name, _ in STEPS}
if unknown:
    raise SystemExit(f"unknown steps {sorted(unknown)}: {', '.join(name for name, _ in STEPS)}")
try:
    for name, fn in STEPS:
        if name in chosen:
            w.run_step(name, fn, keep_going=name not in ("lock", "vault"))
    w.results.append(("app-fill", "not run", "no app with a sign-in form on the image; \"Add this app\" is in src/autofill_tests.rs"))
    w.results.append(("call-mute", "not run", "a call needs a second party: scripts/android-comms.sh's call walks"))
except w.Failed:
    pass
finally:
    rotate(False) if "save-new" in chosen else None
    adb("shell", "settings", "put", "system", "accelerometer_rotation", "1", check=False)
    adb("shell", "rm", "-f", w.config.ui_dump, check=False)
    # the lock cleared (which removes the fingerprints and the device memory key) after a whole walk: the other walks
    # expect a phone with no lock; a run of some steps leaves it for the next
    if not opts.steps:
        adb("shell", "locksettings", "clear", "--old", w.PIN, check=False)
failed = [label for label, result, _ in w.results if result not in ("pass", "not run")]
for label, result, note in w.results:
    print(f"  {result.upper():8} {label}: {note[:300]}")
if failed:
    say(f"FAILED: the autofill walk: {', '.join(failed)}")
    sys.exit(1)
say("PASSED: the autofill walk")
