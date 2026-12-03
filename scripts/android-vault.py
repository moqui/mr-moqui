#!/usr/bin/env python3
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
"""The vault's device memory on the phone (plans/Mobile-Desktop-Exit-Checks.md V5-2, V5-5, V5-6 and V5-7;
docs/security/Vaults.md, The desktop and mobile apps), over the WebView's DevTools socket of a debug build and Android's
own UI (uiautomator), as scripts/android-vault.sh runs it once the server half (mr-boss's acceptance spec
VaultAndroidFixtures: vault.droid with a password and single-use codes) serves and the app is installed with its data
cleared, not started:

- the phone's lock: the PIN set and a fingerprint enrolled in Settings (`adb emu finger touch`) before the app starts,
  as the device memory key is made at its start;
- signs in as vault.droid with a code, opens Commons › Vault, makes the vault key, a shared-key vault and an item, locks
  and opens the key with its passphrase;
- V5-5: Remember for an hour: the app's own dialog (its words name the user quoted, the host and the time; whether
  Remember was enabled at the first read is kept), Remember, the BiometricPrompt answered by the finger; Home and back
  locks it; Open from this device: the dialog, Open, the prompt, the finger, and the key, the vault and the item open
  with no passphrase; again answered by the PIN; Not now refused on the page, a second ask within 30 s refused with no
  dialog, the dialog again after 30 s, left unanswered a minute is a no; the prompt cancelled leaves it locked; a second
  fingerprint enrolled invalidates the key: the passphrase is asked;
- V5-2: the vault open, the power button, the PIN: the vault is locked at its next call;
- V5-7: the page's Lock forgets the memory; sign-out forgets it, and signed in again the passphrase is asked;
- V5-6: with memory set and the app stopped, the device revoked by the user (the server's REST, as a browser does): the
  app signs the account out at its start and the memory goes; taken off the list with the app stopped: Open from this
  device opens nothing and the memory goes; taken off while the key is open from memory: the app's vault locks within
  five minutes.

Each step keeps its evidence (screen.png, logcat.txt, note.txt) in --evidence/<NN-step>/ and the walk fails at the first
step that does not happen, naming it. The lock is cleared at the end (which removes the fingerprints).

    python3 -P android-vault.py --devtools PORT --serial SERIAL --adb ADB --port SERVER_PORT --evidence DIR
"""
import argparse
import http.cookiejar
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ElementTree

import websocket

args = argparse.ArgumentParser()
args.add_argument("--devtools", type=int, required=True)
args.add_argument("--serial", required=True)
args.add_argument("--adb", required=True)
args.add_argument("--port", type=int, required=True)
args.add_argument("--evidence", required=True)
args.add_argument("--skip-taken-off-open", action="store_true", help="leave out the five-minute wait of V5-6's last part")
opts = args.parse_args()

started = time.time()
DEVICE_SERVER = f"http://localhost:{opts.port}"
HOST_SERVER = f"http://127.0.0.1:{opts.port}"
USERNAME = "vault.droid"
PASSWORD = "VaultDroid1!!"
# VaultAndroidFixtures' single-use codes, each good for one sign-in
CODES = ["70320001", "70320002", "70320003", "70320004", "70320005", "70320006", "70320007", "70320008"]
PASSPHRASE = "android vault walk passphrase 2026"
PIN = "1111"
APP = "org.moqui.mobile"
VAULT_PATH = "/qapps/Commons/Vault"
UI_DUMP = "/sdcard/vault-walk-ui.xml"
LOGIN = {"v": 1, "type": "login", "name": "Bank of Droid", "fields": {"username": "droid-at-bank", "password": "hunter2-droid-secret"}}
DECLINE_PAUSE_S = 30
results = []


def say(text):
    print(f"[{time.time() - started:6.1f}s] {text}", flush=True)


def fail(text):
    say("FAILED: " + text)
    calls = None
    if ws is not None:
        try:
            calls = evaluate("JSON.stringify(window.__walk || null)")
        except Exception as err:  # noqa: BLE001 - the page gone: said so
            calls = f"(not read: {err})"
    say(f"the page's calls: {calls}")
    keep("zz-failed", f"FAILED: {text}\nthe page's calls: {calls}")
    sys.exit(1)


def adb(*command, check=True, timeout=60):
    done = subprocess.run([opts.adb, "-s", opts.serial, *command], capture_output=True, text=True, timeout=timeout)
    if check and done.returncode != 0:
        fail(f"adb {' '.join(command)}: {done.stderr.strip() or done.stdout.strip()}")
    return done.stdout


step_no = 0


def keep(label, note):
    """The step's evidence: the screen, the logcat since the last step, and what the step saw."""
    global step_no
    step_no += 1
    folder = os.path.join(opts.evidence, f"{step_no:02d}-{label}")
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, "screen.png"), "wb") as out:
        out.write(subprocess.run([opts.adb, "-s", opts.serial, "exec-out", "screencap", "-p"], capture_output=True, timeout=60).stdout)
    with open(os.path.join(folder, "logcat.txt"), "w") as out:
        out.write(adb("logcat", "-d", check=False))
    adb("logcat", "-c", check=False)
    with open(os.path.join(folder, "note.txt"), "w") as out:
        out.write(f"time: {time.strftime('%Y-%m-%dT%H:%M:%S%z')}\n{note}\n")


def passed(label, note):
    results.append((label, "pass", note))
    say(f"PASS {label}: {note}")
    keep(label, "PASS: " + note)


def differs(label, note):
    """A check whose result differs from what the docs say, kept and reported; the walk goes on and ends failed."""
    results.append((label, "differs", note))
    say(f"DIFFERS {label}: {note}")
    keep(label, "DIFFERS: " + note)


# ---- the page, over the DevTools socket ----

ws = None
next_id = 0


def connect():
    """The DevTools socket of the app's page (adb forward to its WebView's socket): the shell's, or a server page's."""
    global ws
    deadline = time.time() + 30
    pid = ""
    while time.time() < deadline and not pid:
        pid = adb("shell", "pidof", APP, check=False).strip()
        if not pid:
            time.sleep(0.5)
    if not pid:
        fail("the app is not running")
    adb("forward", f"tcp:{opts.devtools}", f"localabstract:webview_devtools_remote_{pid}")
    page = None
    while time.time() < deadline and page is None:
        try:
            pages = json.load(urllib.request.urlopen(f"http://127.0.0.1:{opts.devtools}/json", timeout=5))
            page = next((p for p in pages if p.get("type") == "page"), None)
        except OSError:
            page = None
        if page is None:
            time.sleep(0.5)
    if page is None:
        fail("no page in the app's WebView")
    if ws is not None:
        ws.close()
    # no Origin header: the DevTools socket refuses one it was not started to allow
    ws = websocket.create_connection(page["webSocketDebuggerUrl"], timeout=30, suppress_origin=True)


def cdp(method, **params):
    global next_id
    next_id += 1
    ws.send(json.dumps({"id": next_id, "method": method, "params": params}))
    while True:
        message = json.loads(ws.recv())
        if message.get("id") == next_id:
            return message


def evaluate(expression):
    answer = cdp("Runtime.evaluate", expression=expression, returnByValue=True, awaitPromise=True)
    result = answer.get("result", {})
    if "exceptionDetails" in result:
        details = result["exceptionDetails"]
        return {"__error": (details.get("exception") or {}).get("description") or details.get("text")}
    return result.get("result", {}).get("value")


def safe_evaluate(expression):
    """evaluate, connecting again once when the page went (a new document, the app started again)."""
    try:
        return evaluate(expression)
    except (websocket.WebSocketException, OSError, ConnectionError):
        connect()
        return evaluate(expression)


def wait_for(what, check, timeout):
    """check() (an expression evaluated in the page, or a function here) until truthy; its value. Fails the walk naming
    what did not happen, with the last value."""
    deadline = time.time() + timeout
    value = None
    while time.time() < deadline:
        try:
            value = check() if callable(check) else evaluate(check)
        except (websocket.WebSocketException, OSError, ConnectionError) as err:
            value = {"__error": str(err)}
            try:
                connect()
            except SystemExit:
                raise
            except Exception:  # noqa: BLE001 - the page is loading: tried again
                pass
        if value and not (isinstance(value, dict) and "__error" in value):
            return value
        time.sleep(0.5)
    fail(f"{what} (in {timeout} s; last: {json.dumps(value)[:400]})")


SESSION = "window.BossVaultSession"
VM = """(() => { const find = (vnode) => { if (!vnode) return null; const c = vnode.component;
    if (c && c.type && c.type.name === 'BossVault') return c.proxy;
    if (c) return find(c.subTree);
    return Array.isArray(vnode.children) ? vnode.children.map(find).find(Boolean) || null : null; };
    return window.moqui && moqui.webrootVue ? find(moqui.webrootVue.$.subTree) : null; })()"""


def start(name, expression):
    """A page call that may wait on the app's dialog: started, its answer kept in window.__walk[name] ([outcome])."""
    safe_evaluate(
        f"""(() => {{ window.__walk = window.__walk || {{}}; window.__walk[{json.dumps(name)}] = {{ done: false }};
        Promise.resolve().then(() => ({expression})).then(
            (value) => {{ window.__walk[{json.dumps(name)}] = {{ done: true, ok: true, value: value === undefined ? null : value }}; }},
            (err) => {{ window.__walk[{json.dumps(name)}] = {{ done: true, ok: false, error: String((err && err.message) || err) }}; }});
        return true; }})()"""
    )


def outcome(name, timeout):
    return wait_for(
        f"the page's {name} answered",
        f"(() => {{ const w = window.__walk && window.__walk[{json.dumps(name)}]; return w && w.done ? w : null; }})()",
        timeout,
    )


def page_state():
    return safe_evaluate(
        f"""(() => {{ const s = {SESSION} && {SESSION}.S; if (!s) return null;
        return {{ unlocked: !!s.unlocked, hasKey: !!(s.personal && s.personal.hasKey), memory: s.memory ? {{ available: !!s.memory.available,
        until: s.memory.until || null, kind: s.memory.kind || null }} : null, vaults: (s.vaults || []).map((v) => ({{ id: v.vaultId, open: !!v.open }})),
        notes: (window.__notes || []).slice(),
        url: location.pathname }}; }})()"""
    )


def clear_notes():
    """The page's notifications forgotten; each one shown from now on kept in window.__notes (one may go before it is
    read: Quasar's time out)."""
    safe_evaluate("""(() => { document.querySelectorAll('.q-notification').forEach((n) => n.remove()); window.__notes = [];
        if (!window.__notesSeen) {
            const seen = () => document.querySelectorAll('.q-notification').forEach((n) => { const text = n.innerText.trim();
                if (text && !window.__notes.includes(text)) window.__notes.push(text); });
            window.__notesSeen = new MutationObserver(seen);
            window.__notesSeen.observe(document.body, { childList: true, subtree: true, characterData: true });
        }
        return true; })()""")


def open_vault_page():
    """Commons › Vault from the shell (the server's page, a document of its own, which the app lets call its vault)."""
    connect()
    wait_for("the shell's bridge", "!!(window.moquiDesktop && moquiDesktop.openRemote)", 60)
    safe_evaluate(f"moquiDesktop.openRemote({json.dumps(VAULT_PATH)}).then(() => 'ok', (err) => 'error: ' + String(err && (err.message || err)))")
    vault_page_ready()


def vault_page_ready():
    wait_for(
        "Commons › Vault loaded, its session read",
        f"""(() => {{ const s = {SESSION} && {SESSION}.S; return !!(location.pathname.includes('/Commons/Vault') && window.moquiDesktop
            && moquiDesktop.vault && s && s.config && s.personal && !s.loading); }})()""",
        90,
    )


def lock_page(forget):
    start("lock", f"{SESSION}.lock({{ forget: {'true' if forget else 'false'} }})")
    return outcome("lock", 30)


def memories():
    """The server's list of the devices that remember the key, read by the page (/rest/s1/vault/deviceMemories)."""
    got = safe_evaluate(f"{SESSION}.api('GET', '/deviceMemories').then((answer) => answer.deviceMemoryList || [], (err) => ({{ __error: String(err.message || err) }}))")
    if isinstance(got, dict) and "__error" in got:
        fail(f"the server's device memory list: {got['__error']}")
    return got


def memory_files():
    return adb("shell", "run-as", APP, "ls", "client/vault", check=False).split()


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
        nodes.append(
            {
                "text": node.get("text", ""),
                "desc": node.get("content-desc", ""),
                "id": node.get("resource-id", ""),
                "cls": node.get("class", ""),
                "package": node.get("package", ""),
                "enabled": node.get("enabled") == "true",
                "x": (x1 + x2) // 2,
                "y": (y1 + y2) // 2,
            }
        )
    return nodes


def node_with(nodes, pattern, **match):
    regex = re.compile(pattern, re.I)
    for node in nodes:
        if (regex.search(node["text"]) or regex.search(node["desc"])) and all(node.get(k) == v for k, v in match.items()):
            return node
    return None


def tap(node):
    adb("shell", "input", "tap", str(node["x"]), str(node["y"]))


def finger(finger_id=1):
    adb("emu", "finger", "touch", str(finger_id))
    time.sleep(0.5)
    adb("emu", "finger", "remove", str(finger_id), check=False)


def foreground_app():
    focus = adb("shell", "dumpsys", "window", check=False)
    found = re.search(r"mCurrentFocus=Window\{[^ ]+ [^ ]+ ([^/ }]+)", focus)
    return found.group(1) if found else ""


def bring_app_back():
    adb("shell", "am", "start", "-n", f"{APP}/.MainActivity")
    wait_for("the app in front again", lambda: foreground_app() == APP or None, 20)


def enrolled():
    """The fingerprints enrolled (the fingerprint service's count)."""
    found = re.search(r'"count":(\d+)', adb("shell", "dumpsys", "fingerprint", check=False))
    return int(found.group(1)) if found else 0


def enroll_fingerprint(finger_id):
    """A fingerprint enrolled in Settings, the emulator's sensor touched with `finger_id`; the count checked."""
    before = enrolled()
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
            adb("shell", "input", "text", PIN)
            adb("shell", "input", "keyevent", "KEYCODE_ENTER")
            time.sleep(1.5)
            continue
        # the introduction's buttons (MORE until I AGREE); the sensor's screens have only DO IT LATER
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


def wait_dialog(title, timeout):
    """The app's own vault dialog (VaultConfirm.kt) with `title`: its words and its nodes."""
    return wait_for(
        f"the app's dialog \"{title}\"",
        lambda: (lambda nodes: {"nodes": nodes, "title": node_with(nodes, re.escape(title), package=APP)}
                 if node_with(nodes, re.escape(title), package=APP) else None)(screen_nodes()),
        timeout,
    )


def dialog_message(nodes):
    message = next((n for n in nodes if n["package"] == APP and n["id"].endswith("message")), None)
    return message["text"] if message else ""


def wait_prompt(timeout):
    """The BiometricPrompt of the device memory key (KeyVault.authenticated): its title, in SystemUI."""
    return wait_for(
        "the BiometricPrompt (Open your vault key)",
        lambda: (lambda nodes: nodes if node_with(nodes, r"^Open your vault key$") else None)(screen_nodes()),
        timeout,
    )


def no_dialog_for(seconds):
    """Whether no vault dialog of the app nor a BiometricPrompt showed for `seconds`."""
    deadline = time.time() + seconds
    while time.time() < deadline:
        nodes = screen_nodes()
        if node_with(nodes, r"vault key on this phone\?|key this phone remembers\?|^Open your vault key$"):
            return False
        time.sleep(0.5)
    return True


def answer_dialog(title, button):
    """The dialog answered with `button` once it is enabled (a second after it has the window's focus). Whether the
    first screen read that showed the dialog had the button enabled is kept (`guard`): a read takes about a second, so it
    may come after the button is enabled; VaultConfirmTest checks it is not at first."""
    shown = wait_dialog(title, 60)
    words = dialog_message(shown["nodes"])
    first = node_with(shown["nodes"], f"^{button}$", package=APP)
    guard = {"enabled_at_first_read": first["enabled"] if first else None}
    target = wait_for(f"the dialog's {button} enabled", lambda: node_with(screen_nodes(), f"^{button}$", package=APP, enabled=True), 15)
    keep(f"dialog-{button.lower().replace(' ', '-')}", f"the app's dialog: {title!r}\n{words!r}\nguard: {guard}")
    tap(target)
    return words, guard


# ---- the server, as a browser signed in as the user reads it ----


class Browser:
    """A session of the user on the server from this machine (a password and a code, as a browser signs in)."""

    def __init__(self, code):
        self.jar = http.cookiejar.CookieJar()
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.jar))
        self.token = None
        status, answer = self.request("POST", "/rest/login", {"username": USERNAME, "password": PASSWORD, "code": code})
        if status >= 400 or not (isinstance(answer, dict) and answer.get("loggedIn")):
            fail(f"the browser's sign-in as {USERNAME}: {status} {json.dumps(answer)[:300]}")

    def request(self, method, path, body=None, form=None):
        data = None
        request = urllib.request.Request(HOST_SERVER + path, method=method)
        request.add_header("Accept", "application/json")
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
        token = headers.get("X-CSRF-Token") or headers.get("moquiSessionToken")
        if token:
            self.token = token
        try:
            return status, json.loads(text) if text.strip() else {}
        except ValueError:
            return status, {"text": text[:300]}


codes_used = 0


def next_code():
    global codes_used
    if codes_used >= len(CODES):
        fail("no single-use code left (VaultAndroidFixtures)")
    codes_used += 1
    return CODES[codes_used - 1]


# ---- the app ----


def sign_in():
    connect()
    wait_for("the shell's bridge", "!!(window.moquiDesktop && moquiDesktop.signIn && document.querySelector('.m-shell-sign-in, .q-layout'))", 60)
    signed = safe_evaluate(
        "moquiDesktop.signIn("
        + json.dumps({"server": DEVICE_SERVER, "username": USERNAME, "password": PASSWORD, "code": next_code(), "deviceMode": "personal"})
        + ").then((answer) => JSON.stringify(answer || 'ok'), (err) => 'error: ' + String(err && (err.message || err)))"
    )
    if str(signed).startswith("error") or '"code"' in str(signed):
        fail(f"sign-in as {USERNAME} at {DEVICE_SERVER} with a code: {signed}")
    say(f"signed in as {USERNAME} at {DEVICE_SERVER}")


def stop_app():
    """The app's process ended (a foreground service would keep it from am force-stop's kill: run-as kill -9)."""
    pid = adb("shell", "pidof", APP, check=False).strip()
    adb("shell", "am", "force-stop", APP, check=False)
    if pid and adb("shell", "pidof", APP, check=False).strip():
        adb("shell", "run-as", APP, "kill", "-9", pid, check=False)
    wait_for("the app stopped", lambda: not adb("shell", "pidof", APP, check=False).strip() or None, 20)


def start_app():
    adb("shell", "am", "start", "-W", "-n", f"{APP}/.MainActivity")
    time.sleep(2)
    connect()


def unlock_with_passphrase():
    start("unlock", f"{SESSION}.unlock({json.dumps(PASSPHRASE)})")
    got = outcome("unlock", 60)
    if not got.get("ok"):
        fail(f"the key opened with its passphrase: {got.get('error')}")
    wait_for("the page's key open", f"{SESSION}.S.unlocked === true", 10)


def remember_with_finger(minutes=60):
    clear_notes()
    start("remember", f"{SESSION}.rememberKey({minutes})")
    answer_dialog("Remember your vault key on this phone?", "Remember")
    wait_prompt(30)
    finger(1)
    got = outcome("remember", 60)
    if not got.get("ok"):
        fail(f"the key remembered: {got.get('error')}")
    return got["value"]


def restore():
    """Open from this device, as the page's button calls it (the page shows its refusal as a notification)."""
    clear_notes()
    start("restore", f"{VM}.openFromDevice(null)")


def restore_done(timeout=90):
    outcome("restore", timeout)
    return page_state()


# ---- the walk ----

shared_id = None
item_id = None


def open_item():
    """The shared-key vault and its item opened (the personal key open), its password read."""
    start("item", f"""(async () => {{ const s = {SESSION}; await s.openVault({json.dumps(shared_id)}); const v = s.vault({json.dumps(shared_id)});
        await s.loadItems(v); const body = await s.itemBody({json.dumps(shared_id)}, {json.dumps(item_id)}); return body.fields.password; }})()""")
    return outcome("item", 60)


try:
    adb("logcat", "-c", check=False)
    # ---- the phone's lock and a fingerprint, before the app starts (its device memory key is made at its start) ----
    adb("shell", "locksettings", "clear", "--old", PIN, check=False)
    adb("shell", "locksettings", "set-pin", PIN)
    adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
    enroll_fingerprint(1)
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    passed("lock-and-fingerprint", f"PIN {PIN} set, fingerprint 1 enrolled in Settings by the emulator's sensor")

    start_app()
    sign_in()
    open_vault_page()
    state = page_state()
    if state["hasKey"]:
        fail("vault.droid has a vault key from an earlier run: the walk needs a fresh database (the sh's --db snapshot)")
    # ---- the vault key, a shared-key vault and an item, made in the app's native vault ----
    start("setup", f"""(async () => {{ const s = {SESSION}; await s.strongReady(); await s.makeKey({json.dumps(PASSPHRASE)}); await s.saveKey();
        const id = await s.makeVault('Droid shared', 'VlSharedKey'); await s.refreshVaults(); await s.openVault(id);
        const item = await s.saveItem(id, null, {json.dumps(LOGIN)}); await s.loadItems(s.vault(id)); return {{ id, item }}; }})()""")
    made = outcome("setup", 120)
    if not made.get("ok"):
        fail(f"the vault key, a shared-key vault and an item made: {made.get('error')}")
    shared_id, item_id = made["value"]["id"], made["value"]["item"]
    # the page reads the app's device memory state only when it loads with a key (refresh): a key made on this page has
    # none read until it loads again, so it is read here as a load would
    start("memory", f"{SESSION}.refreshMemory()")
    outcome("memory", 20)
    lock_page(False)
    wait_for("the key locked", f"{SESSION}.S.unlocked === false", 10)
    unlock_with_passphrase()
    state = page_state()
    if not (state["memory"] and state["memory"]["available"]):
        fail(f"device memory offered with the phone's lock set (S.memory: {state['memory']})")
    passed("key-made-and-opened", f"vault key, shared-key vault {shared_id} with an item; locked; opened with the passphrase; device memory offered ({state['memory']})")

    # ---- V5-5: Remember for an hour ----
    clear_notes()
    start("remember", f"{SESSION}.rememberKey(60)")
    words, guard = answer_dialog("Remember your vault key on this phone?", "Remember")
    if '"vault.droid" on localhost' not in words or "1 hour" not in words:
        fail(f"the dialog names \"vault.droid\" on localhost and 1 hour: {words!r}")
    prompt = wait_prompt(30)
    use_pin = node_with(prompt, r"^Use PIN$")
    keep("remember-prompt", f"BiometricPrompt shown; Use PIN offered: {bool(use_pin)}")
    finger(1)
    got = outcome("remember", 60)
    if not got.get("ok"):
        fail(f"the key remembered after the finger: {got.get('error')}")
    until = got["value"].get("until")
    listed = memories()
    files = memory_files()
    if len(listed) != 1 or not any(f.endswith(".memory.json") for f in files):
        fail(f"the server lists one device and the app keeps its memory file (list {listed}, files {files})")
    passed("v5-5-remember", f"dialog words {words!r}; guard {guard}; prompt answered by finger 1; until {until}; server lists {[m.get('deviceName') for m in listed]}; files {files}")

    # ---- Home and back: locked; Open from this device, by the finger ----
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    time.sleep(2)
    bring_app_back()
    connect()
    vault_page_ready()
    start("after-home", f"{SESSION}.openVault({json.dumps(shared_id)}).then(() => 'opened')")
    after_home = outcome("after-home", 30)
    state = page_state()
    if after_home.get("ok") or state["unlocked"]:
        fail(f"the vault locked when the app left the screen (Home), and the page shows it locked at its next call ({after_home}, state {state})")
    keep("home-locked", f"after Home and back, the page's next call: {after_home.get('error')!r}; state {state}")
    restore()
    answer_dialog("Open your vault with the key this phone remembers?", "Open")
    wait_prompt(30)
    finger(1)
    state = restore_done()
    if not state["unlocked"]:
        fail(f"the key opened from the device by the finger (state {state})")
    item = open_item()
    if not item.get("ok") or item.get("value") != LOGIN["fields"]["password"]:
        fail(f"the item opened with no passphrase after the restore: {item}")
    passed("v5-5-restore-finger", "Home and back locked it; Open from this device: dialog, Open, prompt, finger 1; key, vault and item open with no passphrase")

    # ---- again, answered by the PIN ----
    lock_page(False)
    restore()
    answer_dialog("Open your vault with the key this phone remembers?", "Open")
    prompt = wait_prompt(30)
    use_pin = node_with(prompt, r"^Use PIN$")
    if not use_pin:
        fail("the prompt offers Use PIN")
    tap(use_pin)
    time.sleep(1.5)
    keep("pin-entry", "Use PIN tapped")
    adb("shell", "input", "text", PIN)
    adb("shell", "input", "keyevent", "KEYCODE_ENTER")
    state = restore_done()
    if not state["unlocked"]:
        fail(f"the key opened from the device by the PIN (state {state})")
    item = open_item()
    if not item.get("ok"):
        fail(f"the item opened after the restore by the PIN: {item}")
    passed("v5-5-restore-pin", "Open from this device: dialog, Open, prompt, Use PIN, 1111; key, vault and item open")

    # ---- Not now; asked again within 30 s; after 30 s; no answer in a minute ----
    lock_page(False)
    restore()
    answer_dialog("Open your vault with the key this phone remembers?", "Not now")
    declined_at = time.time()
    state = restore_done(30)
    if state["unlocked"] or not any("not confirmed in the app's dialog" in n for n in state["notes"]):
        fail(f"Not now refused on the page (state {state})")
    passed("v5-5-not-now", f"the page shows {state['notes']}")
    # the session's own call, whose refusal the walk reads (the page's button shows it as a notification)
    start("paused", f"{SESSION}.restoreKey()")
    no_dialog = no_dialog_for(4)
    paused = outcome("paused", 30)
    state = page_state()
    if not no_dialog or paused.get("ok") or "declined a moment ago" not in str(paused.get("error")):
        fail(f"a second ask within {DECLINE_PAUSE_S} s refused with no dialog (dialog none: {no_dialog}, answer {paused}, state {state})")
    passed("v5-5-pause", f"asked again {time.time() - declined_at:.0f} s after Not now: no dialog; refused {paused.get('error')!r}")
    time.sleep(max(0, DECLINE_PAUSE_S + 2 - (time.time() - declined_at)))
    restore()
    wait_dialog("Open your vault with the key this phone remembers?", 30)
    asked_at = time.time()
    keep("dialog-after-pause", f"the dialog again {asked_at - declined_at:.0f} s after Not now; left unanswered")
    state = restore_done(90)
    gone = not node_with(screen_nodes(), r"key this phone remembers\?")
    if state["unlocked"] or not gone:
        fail(f"no answer in a minute is a no, and the dialog goes (state {state}, dialog gone {gone})")
    passed("v5-5-no-answer", f"unanswered for {time.time() - asked_at:.0f} s: the page shows {state['notes']}; the dialog is gone")

    # ---- the prompt cancelled ----
    timed_out_at = time.time()
    while True:
        restore()
        if not no_dialog_for(3):
            break
        restore_done(30)
        if time.time() - timed_out_at > 2 * DECLINE_PAUSE_S + 10:
            fail("the dialog again after the pause that followed no answer")
        time.sleep(5)
    answer_dialog("Open your vault with the key this phone remembers?", "Open")
    wait_prompt(30)
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    state = restore_done(150)
    if state["unlocked"]:
        fail(f"the prompt cancelled leaves the key locked (state {state})")
    passed("v5-5-prompt-cancelled", f"the BiometricPrompt cancelled (Back; it has no Cancel button with the PIN allowed): locked, the page shows {state['notes']}")

    # ---- V5-2: the power button ----
    unlock_with_passphrase()
    adb("shell", "input", "keyevent", "KEYCODE_POWER")
    time.sleep(3)
    keep("power-off", "the power button pressed: the screen off")
    adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
    time.sleep(1)
    adb("shell", "wm", "dismiss-keyguard", check=False)
    time.sleep(1.5)
    adb("shell", "input", "text", PIN)
    adb("shell", "input", "keyevent", "KEYCODE_ENTER")
    wait_for("the app in front after the PIN", lambda: foreground_app() == APP or None, 20)
    connect()
    start("after-power", f"{SESSION}.openVault({json.dumps(shared_id)}).then(() => 'opened')")
    after_power = outcome("after-power", 30)
    state = page_state()
    if after_power.get("ok") or state["unlocked"]:
        fail(f"the vault locked with the phone (power button), and the page shows it locked at its next call ({after_power}, state {state})")
    passed("v5-2-power-button", f"after the power button and the PIN, the page's next call: {after_power.get('error')!r}; the page shows it locked: state {state}")

    # ---- a second fingerprint: the key invalidated, the passphrase asked ----
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    enroll_fingerprint(2)
    keep("second-fingerprint", "fingerprint 2 enrolled in Settings")
    bring_app_back()
    connect()
    vault_page_ready()
    restore()
    answer_dialog("Open your vault with the key this phone remembers?", "Open")
    prompted = not no_dialog_for(5)
    if prompted:
        # the Keystore key was not invalidated: the new finger answers the prompt
        keep("new-fingerprint-prompt", "after fingerprint 2, Open from this device showed the BiometricPrompt: answered with finger 2")
        finger(2)
    state = restore_done(60)
    files = memory_files()
    if state["unlocked"] or (state["memory"] and state["memory"]["until"]) or any(f.endswith(".memory.json") for f in files):
        differs("v5-5-new-fingerprint", f"after fingerprint 2 the key was not invalidated: Open showed the BiometricPrompt ({prompted}), finger 2 answered it, and the key opened ({state['unlocked']}); memory {state['memory']}; files {files}")
        lock_page(False)
    else:
        passed("v5-5-new-fingerprint", f"after fingerprint 2: Open asked no prompt ({not prompted}), opened nothing; the page shows {state['notes']}; memory {state['memory']}; files {files}; the passphrase is what opens it")

    # ---- V5-7: the page's Lock (with forget) ----
    unlock_with_passphrase()
    remember_with_finger()
    if len(memories()) != 1:
        fail("the server lists the device after Remember")
    lock_page(True)
    state = page_state()
    listed = memories()
    files = memory_files()
    if (state["memory"] and state["memory"]["until"]) or listed or any(f.endswith(".memory.json") for f in files):
        fail(f"the page's Lock forgets the memory (state {state}, list {listed}, files {files})")
    passed("v5-7-lock", f"Remember again (finger 1), then the page's Lock: memory {state['memory']}, server list {listed}, files {files}")

    # ---- V5-7: sign-out ----
    unlock_with_passphrase()
    remember_with_finger()
    safe_evaluate("moquiDesktop.backToShell().then(() => 'ok', (err) => 'error: ' + String(err && (err.message || err)))")
    time.sleep(2)
    connect()
    wait_for("the shell", "!!(window.moquiDesktop && moquiDesktop.signOut)", 30)
    safe_evaluate("moquiDesktop.signOut(false).then(() => 'ok', (err) => 'error: ' + String(err && (err.message || err)))")
    time.sleep(3)
    files = memory_files()
    keep("signed-out", f"signed out; memory files {files}")
    sign_in()
    open_vault_page()
    state = page_state()
    listed = memories()
    if (state["memory"] and state["memory"]["until"]) or listed or any(f.endswith(".memory.json") for f in files) or state["unlocked"]:
        fail(f"sign-out forgets the memory, and signed in again the passphrase is asked (state {state}, list {listed}, files {files})")
    passed("v5-7-sign-out", f"Remember, then sign-out: files {files}; signed in again: memory {state['memory']}, server list {listed}, key locked (passphrase asked)")

    # ---- V5-6: taken off the list while the key is open from memory: the vault locks within five minutes ----
    if not opts.skip_taken_off_open:
        unlock_with_passphrase()
        remember_with_finger()
        lock_page(False)
        restore()
        answer_dialog("Open your vault with the key this phone remembers?", "Open")
        wait_prompt(30)
        finger(1)
        state = restore_done()
        if not state["unlocked"]:
            fail(f"the key opened from memory before it is taken off (state {state})")
        browser = Browser(next_code())
        status, listed = browser.request("GET", "/rest/s1/vault/deviceMemories")
        rows = (listed or {}).get("deviceMemoryList") or []
        if status >= 400 or len(rows) != 1:
            fail(f"the browser's list of the devices that remember the key: {status} {listed}")
        status, answer = browser.request("DELETE", "/rest/s1/vault/deviceMemories/" + urllib.parse.quote(rows[0]["deviceMemoryId"]))
        if status >= 400:
            fail(f"the browser takes the device off the list: {status} {answer}")
        taken_at = time.time()
        say("taken off the list in the browser while the key is open from memory: waiting for the app's vault to lock")

        def locked_yet():
            start("taken-off", f"{SESSION}.openVault({json.dumps(shared_id)}).then(() => 'opened')")
            got = outcome("taken-off", 30)
            return got if not got.get("ok") else None

        deadline = time.time() + 6 * 60
        locked = None
        while time.time() < deadline and not locked:
            time.sleep(20)
            locked = locked_yet()
        if not locked:
            fail("taken off the list while open from memory, the app's vault locks within five minutes")
        passed("v5-6-taken-off-while-open", f"locked {time.time() - taken_at:.0f} s after the device was taken off the list: {locked.get('error')!r}; state {page_state()}")

    # ---- V5-6: taken off the list with the app stopped ----
    if not page_state()["unlocked"]:
        unlock_with_passphrase()
    remember_with_finger()
    stop_app()
    browser = Browser(next_code())
    status, listed = browser.request("GET", "/rest/s1/vault/deviceMemories")
    rows = (listed or {}).get("deviceMemoryList") or []
    if status >= 400 or len(rows) != 1:
        fail(f"the browser's list of the devices that remember the key: {status} {listed}")
    status, answer = browser.request("DELETE", "/rest/s1/vault/deviceMemories/" + urllib.parse.quote(rows[0]["deviceMemoryId"]))
    if status >= 400:
        fail(f"the browser takes the device off the list: {status} {answer}")
    keep("taken-off-app-stopped", f"the app stopped; the browser took {rows[0].get('deviceName')!r} off the list: {status}")
    start_app()
    open_vault_page()
    restore()
    prompted = None
    if not no_dialog_for(6):
        answer_dialog("Open your vault with the key this phone remembers?", "Open")
        prompted = not no_dialog_for(4)
    state = restore_done(60)
    files = memory_files()
    if state["unlocked"] or any(f.endswith(".memory.json") for f in files):
        fail(f"taken off with the app stopped: Open from this device opens nothing and the memory goes (state {state}, files {files})")
    passed("v5-6-taken-off", f"started again, Open from this device: no BiometricPrompt ({not prompted}), nothing opened; the page shows {state['notes']}; files {files}")

    # ---- V5-6: the device revoked with the app stopped ----
    unlock_with_passphrase()
    remember_with_finger()
    stop_app()
    browser = Browser(next_code())
    status, devices = browser.request("GET", "/qapps/clientDevices")
    phone = [d for d in (devices or {}).get("deviceList") or [] if "sdk_gphone" in str(d.get("deviceName")) or "MR Moqui on" in str(d.get("deviceName"))]
    if status >= 400 or len(phone) != 1:
        fail(f"the browser's list of the user's devices names the phone once: {status} {devices}")
    status, answer = browser.request("POST", "/qapps/revokeClientDevice", form={"loginKey": phone[0]["loginKey"]})
    if status >= 400 or not (answer or {}).get("revoked"):
        fail(f"the browser revokes the phone: {status} {answer}")
    keep("revoked-app-stopped", f"the app stopped; the browser revoked {phone[0].get('deviceName')!r}: {status} {answer}")
    adb("logcat", "-c", check=False)
    start_app()
    wait_for("the shell", "!!(window.moquiDesktop && moquiDesktop.state)", 60)
    shell = wait_for(
        "the app signing the revoked account out at its start",
        lambda: (lambda s: s if isinstance(s, dict) and "__error" not in s and not s.get("signedIn")
                 and not any(a.get("signedIn") for a in (s.get("accounts") or [])) else None)(
            safe_evaluate("moquiDesktop.state().then((s) => s, (err) => ({ __error: String(err.message || err) }))")),
        90,
    )
    files = memory_files()
    if any(f.endswith(".memory.json") for f in files):
        fail(f"the memory goes with the revoked account (files {files})")
    passed("v5-6-revoked", f"started again: the account signed out ({json.dumps(shell)[:300]}); memory files {files}")

    differing = [label for label, result, _ in results if result == "differs"]
    if differing:
        say(f"FAILED: the vault on the phone: every step ran, these differ from the docs: {', '.join(differing)}")
        sys.exit(1)
    say("PASSED: the vault on the phone (V5-2, V5-5, V5-6, V5-7)")
finally:
    adb("shell", "rm", "-f", UI_DUMP, check=False)
    # the lock cleared, which removes the fingerprints: the other walks expect a phone with no lock
    adb("shell", "locksettings", "clear", "--old", PIN, check=False)
    if ws is not None:
        ws.close()
    for label, result, note in results:
        print(f"  {result.upper():5} {label}: {note[:200]}")
