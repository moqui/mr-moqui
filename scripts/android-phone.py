#!/usr/bin/env python3
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
"""The phone APK's checks on the emulator (plans/Testing-Needed.md "Phone role and carrier calls", "SIM texts", "SIM
sync", "Screening and Recents"), over the WebView's DevTools socket of the phone APK's debug build, Android's own UI
(uiautomator), the emulator's console (`adb emu sms send`, `adb emu gsm call`) and a host Chromium, as
scripts/android-phone.sh runs it once its server (mr-boss's acceptance spec PhoneAndroidFixtures: a4.phone with its
Blocked list and no SIM bridge on) serves and the app is installed with its data cleared.

The steps, by Testing-Needed's rows:
- sign-in: a4.phone signed in on the phone and in the browser ("the desktop");
- Roles: role-sms (the phone check's Default texting app: Cancel in the app's dialog; then the RCS warning, Android's
  role dialog and the permissions asked, the row held), role-dialer (Default phone app: the app's dialog, Android's),
  sign-out-role (the last sign-out says MR Moqui is still the texting and phone app, and Change opens Android's default
  apps settings; the default APK beside it named in the check);
- SIM texts: sms-in (a text from the emulator's network: written, notified, listed in Chat), sms-out (a text sent
  from Chat on the SIM), sms-reply and sms-read (the notification's Reply and Mark read), sms-blocked (a Blocked
  number's and a Blocked prefix's texts written, not notified, their threads under Spam and blocked), sms-code (a
  code's notification hidden on a PIN lock screen, with Copy code), sms-links (`sms:` and `smsto:` from another app
  opening Chat's compose), sms-uncertain (a send cut off by
  killing the app), call-reply-text (a call declined with a text, RESPOND_VIA_MESSAGE), role-lost (the SMS role given
  to Google Messages: the row says lost, and back);
- SIM sync: sync-on (Texts on the server: the dialog, the bridge, the threads as rooms on the desktop), sync-send (a
  text written on the desktop goes out on the SIM: by the take at the front and by the 15-minute job; a `simSend` push
  needs a push service), sync-waiting ("Waiting for your phone" with the phone off), sync-read (read on the desktop:
  the SIM thread's notification goes), sync-import (the row's Import again: no duplicates);
- Calls: call-in-locked (a call on a PIN-locked phone: the full-screen ring, Answer, the remote end's hang-up;
  Decline), call-controls (mute, the keypad's tones, the speaker, hold), call-second (a second call: Answer holds the
  first, Swap, Merge where the network allows), call-out (from the shell's Dialer, and from the keypad with no account);
- Screening and Recents: screen-blocked (a Blocked number and a prefix refused and logged), screen-silence (Silence
  unknown callers: an unknown number rings silently, a contact normally), screen-desktop (a block made on the desktop
  holds after the refresh), recents (the Dialer's Recents merging the SIM's calls).

Each check keeps its evidence (screen.png, logcat.txt, note.txt and its own files) in --evidence/<NN-label>/, and its
result (pass, differs, or what failed) is printed at the end. No step dials an emergency number.

    python3 -P android-phone.py --serial S --adb ADB --devtools PORT --server PORT --evidence DIR [--steps a,b,...]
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
from android_walk import adb, browser, differs, fail, keep, node_with, passed, phone, say, screen_nodes, shell_go, tap, wait_node  # noqa: E402

args = argparse.ArgumentParser()
args.add_argument("--serial", required=True)
args.add_argument("--adb", required=True)
args.add_argument("--devtools", type=int, required=True, help="the app's DevTools port; the browser's is the next")
args.add_argument("--server", type=int, required=True, help="the server's port, as this machine and (adb reverse) the phone reach it")
args.add_argument("--evidence", required=True)
args.add_argument("--steps", default="")
args.add_argument("--server-log", default="")
args.add_argument("--sms-holder", default="com.google.android.apps.messaging")
args.add_argument("--dialer-holder", default="com.google.android.dialer")
args.add_argument("--ntfy", type=int, default=0, help="a local ntfy server's port (the push steps); 0: none")
args.add_argument("--keep-going", action="store_true")
opts = args.parse_args()
APP = "org.moqui.phone"
w.setup(opts.adb, opts.serial, opts.evidence, "/sdcard/phone-walk-ui.xml", app=APP)
phone.port = opts.devtools
browser.port = opts.devtools + 1  # a4.phone on "the desktop"
desktop = browser

PASSWORD = "Cinder-quartz-46!"
PHONE_USER = "a4.phone"
SERVER = f"http://localhost:{opts.server}"
HOST = f"http://127.0.0.1:{opts.server}"
# the emulator's network: a sender in no contact, a contact (added by the walk), the Blocked number and one under the
# Blocked prefix (PhoneAndroidFixtures), and the number the desktop blocks
STRANGER = "6505551212"
FRIEND = "6505553434"
FRIEND_NAME = "Fran Friend"
BLOCKED = "6505550199"
BLOCKED_PREFIXED = "6505550771"
DESKTOP_BLOCKED = "6505556060"
OWN = "+15555215554"  # the emulator SIM's own number
state = {}
STEPS = {}


def step(name):
    def register(fn):
        STEPS[name] = fn
        return fn
    return register


# ---- the emulator's console, the roles, the phone's stores ----


def emu(*command):
    """The emulator's console (`adb emu`): a text or a call from the network."""
    out = adb("emu", *command, check=False)
    if "KO" in out:
        fail(f"adb emu {' '.join(command)}: {out.strip()}")
    return out


def gsm_calls():
    """The phone's live calls, as Telecom has them (`adb emu gsm list` prints nothing on this image): [(id, state)]."""
    return telecom_state()["calls"]


CALLERS = []


def gsm_clear():
    """Every call the walk made from the network ended (`adb emu gsm cancel`)."""
    for number in set(CALLERS):
        adb("emu", "gsm", "cancel", number, check=False)
    CALLERS.clear()
    time.sleep(1)
    # a call the network does not end (a conference's): ended on the phone
    for _ in range(3):
        if not telecom_state()["calls"]:
            break
        adb("shell", "input", "keyevent", "KEYCODE_ENDCALL", check=False)
        time.sleep(1.5)


def role_holder(role):
    return adb("shell", "cmd", "role", "get-role-holders", f"android.app.role.{role}", check=False).strip()


def permission_states(names):
    """Each permission's grant for the app (`dumpsys package`): {name: granted}."""
    dump = adb("shell", "dumpsys", "package", APP, check=False)
    out = {}
    for name in names:
        found = re.search(rf"android\.permission\.{name}: granted=(true|false)", dump)
        out[name] = found.group(1) == "true" if found else None
    return out


def content_rows(uri, projection, where=None, sort=None):
    """Rows of a content provider, as the shell reads them (`content query`): a list of {column: text}."""
    command = ["shell", "content", "query", "--uri", uri, "--projection", ":".join(projection)]
    if where:
        command += ["--where", shlex.quote(where)]
    if sort:
        command += ["--sort", shlex.quote(sort)]
    rows = []
    for line in adb(*command, check=False).splitlines():
        if not line.startswith("Row:"):
            continue
        row = {}
        for column in projection:
            found = re.search(rf"\b{column}=(.*?)(?=, [a-z_]+=|$)", line)
            row[column] = found.group(1) if found else None
        rows.append(row)
    return rows


def sms_rows(address=None, limit=10):
    where = f"address LIKE '%{address[-7:]}'" if address else None
    return content_rows("content://sms", ["_id", "thread_id", "address", "body", "type", "status", "read", "seen", "date"],
                        where, "_id DESC")[:limit]


def notifications():
    """The app's notifications now (`dumpsys notification --noredact`): each one's tag, id, channel, title, text and
    visibility."""
    dump = adb("shell", "dumpsys", "notification", "--noredact", check=False)
    out = []
    for block in re.split(r"\n\s+NotificationRecord\(", dump)[1:]:
        if f"pkg={APP}" not in block.split("\n", 1)[0]:
            continue
        def field(pattern):
            found = re.search(pattern, block)
            return found.group(1).strip() if found else ""
        out.append({"tag": field(r"tag=(\S+)"), "id": field(r" id=(\d+)"), "channel": field(r"channel=(\S+)"),
                    "title": field(r"android\.title=String \((.*?)\)\n"), "text": field(r"android\.text=String \((.*?)\)\n"),
                    "visibility": field(r"vis=([A-Z_0-9-]+)"), "actions": re.findall(r"\[\d+\] \"(.*?)\"", block)})
    return out


def sim_notification(pattern, timeout=0):
    """The SIM texts' notification (tag `sim`) whose title or text matches, waiting up to `timeout` seconds."""
    deadline = time.time() + timeout
    while True:
        found = next((n for n in notifications() if n["tag"] == "sim" and re.search(pattern, n["title"] + " " + n["text"], re.I)), None)
        if found or time.time() >= deadline:
            return found
        time.sleep(0.5)


def open_shade():
    adb("shell", "cmd", "statusbar", "expand-notifications", check=False)
    time.sleep(1.5)


def close_shade():
    adb("shell", "cmd", "statusbar", "collapse", check=False)
    time.sleep(0.5)


def home():
    """Awake, the keyguard (left by a step that locked the phone, its PIN cleared) dismissed, the launcher in front."""
    adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
    if w.locked():
        adb("shell", "wm", "dismiss-keyguard", check=False)
        time.sleep(1.5)
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    time.sleep(1)


def front():
    """The app in front again (its launcher activity), its page reconnected."""
    adb("shell", "am", "start", "-n", f"{APP}/org.moqui.mobile.MainActivity", check=False)
    time.sleep(2)
    phone.connect()


# ---- sign-ins, the shell's check, Chat ----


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


def desktop_ready():
    try:
        desktop.connect()
    except w.Failed:
        browser_sign_in(desktop, PHONE_USER)
        return
    if desktop.evaluate("!!(window.moqui && moqui.webrootVue && moqui.webrootVue.userId)") is not True:
        browser_sign_in(desktop, PHONE_USER)


SHELL_VM = "moqui.webrootVue"  # the shell (DesktopShell) is the root component


def push_check():
    """The shell's notification check opened, read once its state came: its rows ({key: {ok, label, caption, fix}})."""
    w.to_shell()
    phone.evaluate(f"(() => {{ const s = {SHELL_VM}; if (s) s.openPushCheck(); return !!s; }})()")
    phone.wait("the notification check's rows", f"(() => {{ const s = {SHELL_VM}; return !!(s && s.pushBox.loaded); }})()", 30)
    time.sleep(0.5)
    rows = phone.evaluate(f"(() => {{ const s = {SHELL_VM}; return Object.fromEntries(s.pushRows.map((r) => [r.key, {{ ok: r.ok, label: r.label, caption: r.caption || '', fix: r.fix || null, fixLabel: r.fixLabel || null }}])); }})()")
    return rows or {}


def close_push_check():
    phone.evaluate(f"(() => {{ const s = {SHELL_VM}; if (s) s.pushBox.open = false; return true; }})()")
    time.sleep(0.5)


def tap_row_fix(key):
    """The check row's button (Make default, Turn on, Turn off), clicked in the page."""
    clicked = phone.evaluate(f"(() => {{ const b = document.querySelector('.m-shell-push-row[data-check={key}] button'); if (b) b.click(); return !!b; }})()")
    if not clicked:
        fail(f"no button on the check's {key} row")


def sim_state():
    return phone.evaluate("moquiDesktop.sim.state().then((s) => s, (e) => ({ __error: String(e && (e.message || e)) }))")


def sim_call(member, args_obj=None):
    return phone.evaluate(f"moquiDesktop.sim.{member}({json.dumps(args_obj or {})}).then((s) => s, (e) => ({{ __error: String(e && (e.message || e)) }}))")


def android_button(pattern, timeout=15, package=None):
    """A button of Android's own UI (a dialog, the permission controller), tapped."""
    match = {"package": package} if package else {}
    node = wait_node(f"the button {pattern}", pattern, timeout, **match)
    tap(node)
    time.sleep(1.2)
    return node


def screen_text():
    return " | ".join(n["text"] or n["desc"] for n in screen_nodes() if n["text"] or n["desc"])


# ---- the steps ----


def answer_first_ask():
    """The app's question after the first sign-in (notifications and the microphone, with its reason): Continue, then
    Android's questions allowed. What was asked, as said."""
    asked = []
    node = None
    deadline = time.time() + 20
    while time.time() < deadline and node is None:
        node = node_with(screen_nodes(), r"^CONTINUE$", package=APP)
        if node is None:
            time.sleep(0.5)
    if node is None:
        return asked
    asked.append("the app's reason (Calls and notifications)")
    tap(node)
    time.sleep(1.5)
    for _ in range(4):
        nodes = screen_nodes()
        allow = node_with(nodes, r"^(While using the app|Allow)$", package="com.google.android.permissioncontroller")
        if not allow:
            break
        question = next((n["text"] for n in nodes if n["text"].startswith("Allow ")), "?")
        asked.append(question)
        tap(allow)
        time.sleep(1.5)
    return asked


def push_record():
    raw = adb("shell", "run-as", APP, "cat", "client/push.json", check=False)
    try:
        return json.loads(raw)
    except ValueError:
        return {}


# The shell's one-time offers at a first start, each closed so it covers no later step: the phone APK's "Two MR Moqui
# apps" when the default APK is installed too, and the contacts sync's offer on a server with mr-mantle.
ONE_TIME_OFFERS = {"Two MR Moqui apps": "OK", "Contacts on this phone": "Not now"}


def dismiss_offers(wait=10):
    """Close the one-time offers that show within `wait` seconds (more than one may come, one after another): the
    titles closed."""
    closed = []
    deadline = time.time() + wait
    while time.time() < deadline:
        nodes = screen_nodes()
        title = next((n["text"] for n in nodes if n["text"] in ONE_TIME_OFFERS), None)
        if title:
            button = next((n for n in nodes if n["text"] == ONE_TIME_OFFERS[title] and n["package"] == APP), None)
            if button:
                tap(button)
                closed.append(title)
                time.sleep(1)
                deadline = max(deadline, time.time() + 3)
                continue
        time.sleep(1)
    return closed


@step("sign-in")
def sign_in_step():
    w.start_app()
    sign_in_api(SERVER)
    asked = answer_first_ask()
    desktop_ready()
    state["account"] = (w.shell_state() or {}).get("current")
    other_app = dismiss_offers()
    note = (f"signed in as {PHONE_USER} at {SERVER}: {w.shell_state()}; the desktop as {PHONE_USER}; asked: {asked}"
            f"; one-time offers closed: {other_app}")
    if opts.ntfy:
        # the local ntfy server's endpoint, taken by the app and registered with the server (the app registers its
        # distributor at its start: started again once signed in)
        deadline = time.time() + 60
        record = push_record()
        restarted = False
        while time.time() < deadline and not (record.get("registered") and str(record.get("endpoints", {}).get(state["account"], "")).startswith(f"http://localhost:{opts.ntfy}/")):
            if not restarted and time.time() + 45 > deadline and not record.get("endpoints"):
                restarted = True
                w.restart("the distributor's registration")
            time.sleep(3)
            record = push_record()
        endpoint = record.get("endpoints", {}).get(state["account"])
        if not record.get("registered") or not str(endpoint).startswith(f"http://localhost:{opts.ntfy}/"):
            fail(f"the local ntfy endpoint was not registered: {json.dumps(record)[:400]}")
        note += f"; the push endpoint {endpoint}, registered {record.get('registered')}"
    passed("signed-in", note)


# ---- the roles ----


def role_back(role, holder):
    """The role given back to the phone's own app (as before the walk), so the role's steps start from it."""
    if holder and APP in role_holder(role):
        adb("shell", "cmd", "role", "add-role-holder", f"android.app.role.{role}", holder, check=False)
        time.sleep(2)


def ask_role(row, title_pattern):
    """The check's row's Make default: the app's own dialog (its title and words)."""
    push_check()
    tap_row_fix(row)
    node = wait_node(f"the app's dialog for {row}", title_pattern, 15, package=APP)
    words = " ".join(n["text"] for n in screen_nodes() if n["package"] == APP and n["text"] and n["text"] not in ("Continue", "Cancel"))
    return node, words


def android_role_dialog(pick_label="MR Moqui Phone"):
    """Android's role dialog (the permission controller's sheet): its title and choices, the app picked, Set as
    default."""
    title = wait_node("Android's role dialog", r"^Set .* as your default", 15)
    shown = [n["text"] for n in screen_nodes() if n["text"]]
    android_button(rf"^{re.escape(pick_label)}$")
    granted_note = next((t for t in (n["text"] for n in screen_nodes()) if t.startswith("This app will be allowed")), "")
    android_button(r"^Set as default$")
    return title["text"], shown, granted_note


ROLE_PERMISSIONS = ["READ_SMS", "SEND_SMS", "RECEIVE_SMS", "RECEIVE_MMS", "RECEIVE_WAP_PUSH", "READ_PHONE_STATE",
                    "POST_NOTIFICATIONS", "CALL_PHONE", "READ_CALL_LOG", "WRITE_CALL_LOG", "READ_CONTACTS"]


@step("role-sms")
def role_sms():
    """Default texting app: Cancel in the app's dialog takes nothing; then the RCS warning, Continue, Android's dialog,
    the app picked: the role held, the SMS permissions and (Android 13+) notifications granted, the row held."""
    role_back("SMS", opts.sms_holder)
    role_back("DIALER", opts.dialer_holder)
    # notifications off first, so the role's grant (or the app's own question after it) is seen giving them
    adb("shell", "pm", "revoke", APP, "android.permission.POST_NOTIFICATIONS", check=False)
    time.sleep(1)
    w.start_app()
    phone.wait("the shell", "!!(window.moquiDesktop && moqui.webrootVue && document.querySelector('.q-layout'))", 60)
    before = permission_states(ROLE_PERMISSIONS)
    _, words = ask_role("simSms", r"texting app\?$")
    if "RCS" not in words:
        differs("role-sms-warning", f"the app's dialog has no RCS warning: {words}")
    android_button(r"^Cancel$", package=APP)
    cancelled = (sim_state() or {}).get("sms", {})
    if cancelled.get("held") or APP in role_holder("SMS"):
        fail(f"Cancel in the app's dialog took the role: {cancelled}")
    keep("role-sms-cancel", f"the app's dialog: {words}; Cancel: SMS role {role_holder('SMS')}, state {cancelled}")
    ask_role("simSms", r"texting app\?$")
    android_button(r"^Continue$", package=APP)
    title, shown, grants = android_role_dialog()
    asked = []
    for _ in range(4):
        allow = node_with(screen_nodes(), r"^(Allow|While using the app)$", package="com.google.android.permissioncontroller")
        if not allow:
            break
        asked.append(next((n["text"] for n in screen_nodes() if n["text"].startswith("Allow ")), "?"))
        tap(allow)
        time.sleep(1.5)
    phone.wait("the state held", "moquiDesktop.sim.state().then((s) => s.sms && s.sms.held === true)", 20)
    rows = push_check()
    after = permission_states(ROLE_PERMISSIONS)
    note = (f"Android's dialog: {title} {shown}; {grants}; asked after it: {asked or 'nothing (all granted with the role)'}; "
            f"SMS role {role_holder('SMS')}; row {rows.get('simSms')}; sync row {rows.get('simSync')}; permissions before {before}, after {after}")
    if APP not in role_holder("SMS") or not (rows.get("simSms") or {}).get("ok"):
        fail("the role was not held: " + note)
    missing = [name for name in ("READ_SMS", "SEND_SMS", "RECEIVE_SMS", "RECEIVE_MMS", "RECEIVE_WAP_PUSH", "READ_PHONE_STATE", "POST_NOTIFICATIONS") if not after.get(name)]
    if missing:
        differs("role-sms", f"held, but {missing} not granted: " + note)
    else:
        passed("role-sms", note)
    close_push_check()


@step("role-dialer")
def role_dialer():
    """Default phone app: the app's dialog (emergency calls stay with the carrier), Continue, Android's dialog, the app
    picked: the role held, the call permissions granted, the row held."""
    role_back("DIALER", opts.dialer_holder)
    w.to_shell()
    _, words = ask_role("simDialer", r"phone app\?$")
    android_button(r"^Continue$", package=APP)
    title, shown, grants = android_role_dialog()
    phone.wait("the state held", "moquiDesktop.sim.state().then((s) => s.dialer && s.dialer.held === true)", 20)
    rows = push_check()
    state_now = sim_state()
    note = (f"the app's dialog: {words}; Android's: {title} {shown}; {grants}; phone role {role_holder('DIALER')}; "
            f"row {rows.get('simDialer')}; state {state_now}; permissions {permission_states(ROLE_PERMISSIONS)}")
    if APP not in role_holder("DIALER") or (state_now or {}).get("dialer", {}).get("missing"):
        fail("the phone role was not held whole: " + note)
    if "mergency" not in words:
        differs("role-dialer", "the app's dialog does not say where emergency calls go: " + note)
    else:
        passed("role-dialer", note)
    close_push_check()


@step("sign-out-role")
def sign_out_role():
    """The last account's sign-out while MR Moqui holds the roles: the dialog says "MR Moqui is still your texting app
    and your phone app", and its Change opens Android's default apps settings (no app gives a role back by itself); the
    walk then stays signed in. And the default APK beside this one (org.moqui.mobile, left installed): the check's row says
    to remove it."""
    front()
    w.to_shell()
    phone.evaluate(f"(() => {{ {SHELL_VM}.signOut(); return true; }})()")
    words = phone.wait("the sign-out's role notice", "document.querySelector('.m-shell-sign-out-role') && document.querySelector('.m-shell-sign-out-role').innerText", 20)
    phone.evaluate("[...document.querySelectorAll('.m-shell-sign-out-role button')].find((x) => x.innerText.trim() === 'Change').click()")
    time.sleep(3)
    opened = resumed_activity()
    folder = keep("sign-out-role-settings", f"after Change: {opened}")
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    time.sleep(1.5)
    front()
    w.to_shell()
    phone.evaluate(f"(() => {{ {SHELL_VM}.signOutBox.open = false; return true; }})()")
    signed_in = phone.evaluate(f"!!{SHELL_VM}.currentId")
    installed = APP != "org.moqui.mobile" and "package:org.moqui.mobile" in adb("shell", "pm", "list", "packages", "org.moqui.mobile", check=False)
    other = (sim_state() or {}).get("sms", {}).get("otherAppInstalled")
    rows = push_check()
    close_push_check()
    note = (f"the notice {words!r}; Change opened {opened} ({folder}); still signed in {signed_in}; the default APK installed "
            f"{installed}, the state's otherAppInstalled {other}, its row {rows.get('simOtherApp')}")
    ok = ("still your texting app" in (words or "") and "phone app" in (words or "") and opened
          and re.search(r"permissioncontroller|settings", opened, re.I) and signed_in and other == installed
          and bool(rows.get("simOtherApp")) == installed)
    (passed if ok else differs)("sign-out-role", note)


# ---- SIM texts ----


def stamp():
    return int(time.time()) % 100000


def wait_sms(address, text, timeout=30, kind=None):
    """The provider's row of `text` with `address` (and type: 1 received, 2 sent), waited for; None."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        for row in sms_rows(address, 20):
            if text in (row.get("body") or "") and (kind is None or row.get("type") == str(kind)):
                return row
        time.sleep(0.5)
    return None


def open_thread(number):
    """Chat's SIM thread of `number` opened from the room list (the Phone section)."""
    shell_go("/qapps/Comms/Chat")
    phone.wait(f"the thread {number} listed", f"!![...document.querySelectorAll('.m-chat-home-row, .q-item--clickable')].find((r) => r.innerText.includes({json.dumps(number)}))", 30)
    phone.evaluate(f"[...document.querySelectorAll('.m-chat-home-row, .q-item--clickable')].find((r) => r.innerText.includes({json.dumps(number)})).click()")
    phone.wait(f"the thread {number} open", "!!document.querySelector('.q-page-container textarea')", 20)
    time.sleep(1)


def thread_send(text):
    phone.evaluate("(() => { const t = document.querySelector('.q-page-container textarea'); t.focus(); t.select(); document.execCommand('delete'); return true; })()")
    phone.insert(".q-page-container textarea", text)
    time.sleep(0.4)
    if not phone.evaluate("(() => { const b = document.querySelector('.q-page-container button[aria-label=Send]'); if (b) b.click(); return !!b; })()"):
        fail("the thread's Send")


def page_text():
    return phone.evaluate("(document.querySelector('.q-page-container') || document.body).innerText") or ""


def shade_notification(pattern):
    """The shade opened and the notification whose text matches expanded: it and the shade's nodes."""
    open_shade()
    nodes = screen_nodes()
    node = node_with(nodes, pattern)
    if not node:
        return None, nodes
    if node_with(nodes, r"^Mark read$"):
        return node, nodes
    adb("shell", "input", "swipe", str(node["x"]), str(node["y"]), str(node["x"]), str(node["y"] + 400), "300")
    time.sleep(1.5)
    return node, screen_nodes()


def clear_sim_notifications():
    adb("shell", "cmd", "notification", "cancel_all", check=False)  # (a no-op on builds without it)
    for n in notifications():
        if n["tag"] == "sim":
            adb("shell", "service", "call", "notification", "1", check=False)
            break


@step("sms-in")
def sms_in():
    """A text from the emulator's network (`adb emu sms send`): written to the provider's inbox, notified on the
    channel Texts with Reply and Mark read and the sender's number, and listed in Chat's Phone section."""
    w.to_shell()
    home()
    text = f"Hello from the network {stamp()}"
    sent = time.time()
    emu("sms", "send", STRANGER, text)
    row = wait_sms(STRANGER, text, 30, 1)
    found = sim_notification(re.escape(text), 20)
    shown = round(time.time() - sent, 1)
    front()
    threads = sim_call("threads")
    listed = any(text in (t.get("snippet") or "") for t in (threads or {}).get("threads", []))
    note = f"the provider's row {row}; the notification after {shown} s: {found}; threads {threads}"
    if not row or not found:
        fail("the text was not kept and notified: " + note)
    if found["channel"] != "sim-texts" or "Reply" not in found["actions"] or "Mark read" not in found["actions"] or not listed:
        differs("sms-in", note)
    else:
        passed("sms-in", note)


@step("sms-out")
def sms_out():
    """A text sent from Chat's SIM thread: the provider's sent row (type 2) delivered (status 0), and the thread says
    Delivered."""
    open_thread("+1" + STRANGER)
    unread = (sim_state() or {})
    text = f"Out from the phone {stamp()}"
    thread_send(text)
    phone.wait("Delivered in the thread", f"(document.querySelector('.q-page-container').innerText.split({json.dumps(text)})[1] || '').includes('Delivered')", 30)
    row = wait_sms(STRANGER, text, 30, 2)
    deadline = time.time() + 20
    while time.time() < deadline and row and row.get("status") != "0":
        time.sleep(1)
        row = wait_sms(STRANGER, text, 5, 2)
    note = f"the provider's row {row}; the thread: {page_text()[-200:]!r}; state {unread}"
    if not row or row.get("status") != "0":
        differs("sms-out", note)
    else:
        passed("sms-out", note)


@step("sms-reply")
def sms_reply():
    """The notification's Reply in the shade (the app in the background): the reply sent on the SIM to the sender, the
    thread read and its notification gone."""
    home()
    text = f"Reply to me {stamp()}"
    emu("sms", "send", STRANGER, text)
    if not sim_notification(re.escape(text), 20):
        fail("no notification of the text")
    node, nodes = shade_notification(re.escape(text))
    reply = node_with(nodes, r"^Reply$")
    if not reply:
        close_shade()
        fail(f"no Reply in the shade: {[n['text'] for n in nodes if n['text']][:30]}")
    tap(reply)
    time.sleep(1.5)
    answer = f"Answered in the shade {stamp()}"
    adb("shell", "input", "text", answer.replace(" ", "%s"))
    time.sleep(0.5)
    send = node_with(screen_nodes(), r"^Send$")
    if send:
        tap(send)
    else:
        adb("shell", "input", "keyevent", "KEYCODE_ENTER")
    replied = time.time()
    time.sleep(1)
    shade_after = [n["text"] for n in screen_nodes() if n["text"]]
    close_shade()
    row = wait_sms(STRANGER, answer, 30, 2)
    received = wait_sms(STRANGER, text, 2, 1)
    # the thread's notification goes with the reply (Android shows the reply's spinner until the app updates or
    # cancels it)
    left, gone_after = None, None
    while time.time() - replied < 20:
        left = sim_notification(re.escape(text))
        if not left:
            gone_after = round(time.time() - replied, 1)
            break
        time.sleep(0.5)
    note = (f"the reply's row {row}; the text's row (read) {received}; the shade a second after Send: {shade_after}; "
            f"the notification gone after {gone_after} s (left: {left})")
    open_shade()  # the screenshot shows the shade: the thread's notification there or gone
    if not row or row.get("status") not in ("0", "-1") or left:
        differs("sms-reply", note)
    else:
        passed("sms-reply", note)
    close_shade()


@step("sms-read")
def sms_read():
    """The notification's Mark read: the thread read in the provider and the notification gone, no app opened."""
    home()
    text = f"Mark me read {stamp()}"
    emu("sms", "send", STRANGER, text)
    if not sim_notification(re.escape(text), 20):
        fail("no notification of the text")
    node, nodes = shade_notification(re.escape(text))
    mark = node_with(nodes, r"^Mark read$")
    if not mark:
        close_shade()
        fail("no Mark read in the shade")
    tap(mark)
    time.sleep(2)
    close_shade()
    row = wait_sms(STRANGER, text, 5, 1)
    left = sim_notification(re.escape(text), 2)
    note = f"the text's row {row}; its notification after: {left}; in front: {w.focus_window()}"
    if not row or row.get("read") != "1" or left:
        differs("sms-read", note)
    else:
        passed("sms-read", note)


@step("sms-blocked")
def sms_blocked():
    """Texts from the Blocked number and from a number under the Blocked prefix (PhoneAndroidFixtures): written to the
    provider, not notified; a text from another number in the same minute is."""
    front()  # the screening's copy is refreshed as the app comes to the front
    time.sleep(3)
    home()
    out = {}
    for number in (BLOCKED, BLOCKED_PREFIXED):
        text = f"From a blocked number {number[-4:]} {stamp()}"
        emu("sms", "send", number, text)
        out[number] = {"row": wait_sms(number, text, 20, 1), "notification": sim_notification(re.escape(text), 8)}
    control = f"Not blocked {stamp()}"
    emu("sms", "send", STRANGER, control)
    out["control"] = sim_notification(re.escape(control), 20)
    # their threads: marked blocked by the app, out of Chat's rail and under Spam & blocked
    front()
    threads = (sim_call("threads") or {}).get("threads", [])
    out["blocked"] = {t["key"]: t.get("blocked") for t in threads}
    ids = ["sim:" + str(t["threadId"]) for t in threads if t.get("key") in ("+1" + BLOCKED, "+1" + BLOCKED_PREFIXED)]
    shell_go("/qapps/Comms/Chat")
    phone.wait("the rail", "!!document.querySelector('[data-room]')", 30)
    time.sleep(3)
    rail = phone.evaluate("[...document.querySelectorAll('[data-room]')].map((r) => r.getAttribute('data-room'))") or []
    phone.evaluate("(() => { const c = document.querySelector('[data-filter=spam]'); if (c) c.click(); return !!c; })()")
    time.sleep(2)
    spam = phone.evaluate("[...document.querySelectorAll('[data-room]')].map((r) => r.getAttribute('data-room'))") or []
    out["rail"], out["spam"] = [i for i in rail if i in ids], [i for i in spam if i in ids]
    keep("sms-blocked-spam", f"Spam & blocked: {spam}")
    phone.evaluate("(() => { const c = document.querySelector('[data-filter=all]'); if (c) c.click(); return !!c; })()")
    note = json.dumps(out)
    ok = (all(out[n]["row"] and not out[n]["notification"] for n in (BLOCKED, BLOCKED_PREFIXED)) and out["control"]
          and ids and not out["rail"] and sorted(out["spam"]) == sorted(ids)
          and all(out["blocked"].get("+1" + n) is True for n in (BLOCKED, BLOCKED_PREFIXED)) and out["blocked"].get("+1" + STRANGER) is False)
    (passed if ok else differs)("sms-blocked", note)


@step("sms-code")
def sms_code():
    """A text with a one-time code on a PIN-locked phone: its notification is secret (nothing of it on the lock screen),
    a plain text's is private (its sender and "Contents hidden"); unlocked, the code's text shows in the shade. Copy
    code: whether the SIM text's notification has it."""
    adb("shell", "locksettings", "set-pin", "1111", check=False)
    try:
        w.lock_phone()
        plain = f"Plain text beside the code {stamp()}"
        emu("sms", "send", STRANGER, plain)
        sim_notification(re.escape(plain), 20)
        code = f"{100000 + stamp():06d}"
        text = f"Your verification code is {code}"
        emu("sms", "send", FRIEND, text)
        found = sim_notification(re.escape(code), 20)
        time.sleep(2)
        adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
        time.sleep(2)
        locked_nodes = screen_nodes()
        on_lock = [n["text"] for n in locked_nodes if n["text"]]
        folder = keep("sms-code-lock-screen", f"the lock screen (locked: {w.locked()}) after a plain text and a code: {on_lock}")
        code_shown = any(code in t or "verification" in t for t in on_lock)
        plain_shown = any(plain in t for t in on_lock)
        w.unlock_phone()
        open_shade()
        in_shade = [n["text"] for n in screen_nodes() if n["text"]]
        # Copy code: an action of the notification (dumpsys), whether or not the shade shows it expanded
        copy = node_with(screen_nodes(), r"^Copy code$") or "Copy code" in ((found or {}).get("actions") or [])
        close_shade()
        note = (f"the code's notification {found}; on the lock screen {on_lock} (the plain text shown: {plain_shown}, the "
                f"code: {code_shown}; {folder}); unlocked, the shade: {in_shade}; Copy code: {bool(copy)}")
        if not found or found["visibility"] not in ("SECRET", "-1") or code_shown or not any(code in t for t in in_shade):
            differs("sms-code", note)
        else:
            passed("sms-code", note)
        if not copy:
            differs("sms-code-copy", "the SIM text's notification has no Copy code (the chat push's has): " + note)
    finally:
        adb("shell", "locksettings", "clear", "--old", "1111", check=False)


@step("sms-links")
def sms_links():
    """`smsto:` (SENDTO, as Contacts' message button sends it) and `sms:` (VIEW, as a browser's link opens it), each
    with a body: the app opens Chat's compose to that number with the text, through its nonce."""
    out = {}
    for scheme, action, number, body in (("smsto", "android.intent.action.SENDTO", FRIEND, "From a smsto link"),
                                         ("sms", "android.intent.action.VIEW", STRANGER, "From a sms link")):
        home()
        uri = f"{scheme}:{number}?body={body.replace(' ', '%20')}"
        adb("shell", "am", "start", "-a", action, "-d", shlex.quote(uri), check=False)
        time.sleep(3)
        # VIEW is no part of the SMS role's defaults: Android asks which app opens it (Open with), as for a browser's link
        chooser = node_with(screen_nodes(), r"^Open with")
        if chooser:
            # the list of apps, or (after a choice once) "Open with MR Moqui Phone" with Just once
            if not re.search(r"MR Moqui Phone", chooser["text"]):
                android_button(r"^MR Moqui Phone$")
            just = node_with(screen_nodes(), r"^Just once$")
            if just:
                tap(just)
            time.sleep(3)
        phone.connect()
        seen = phone.wait(f"Chat's compose from the {scheme}: link", f"""(() => {{ const t = document.querySelector('.q-page-container textarea');
            const page = (document.querySelector('.q-page-container') || document.body).innerText;
            return page.includes({json.dumps(number[-4:])}) ? {{ href: location.href, text: t ? t.value : null, page: page.slice(0, 300) }} : null; }})()""", 20)
        out[scheme] = seen
        keep(f"sms-links-{scheme}", f"{uri} ({action}{', Open with: MR Moqui Phone, Just once' if chooser else ''}): {json.dumps(seen)}")
    # each opens the number's own thread (it has texts from the steps before: not "No messages yet") with its own text
    wanted = {"smsto": "From a smsto link", "sms": "From a sms link"}
    ok = all((out[s] or {}).get("text") == wanted[s] and "No messages yet" not in (out[s] or {}).get("page", "") for s in out)
    (passed if ok else differs)("sms-links", json.dumps(out))


@step("role-lost")
def role_lost():
    """The SMS role given to Google Messages (as a person picking it in Settings does): the check's row says another app
    is the texting app now; given back to the app, held again."""
    adb("shell", "cmd", "role", "add-role-holder", "android.app.role.SMS", opts.sms_holder, check=False)
    time.sleep(2)
    front()
    rows = push_check()
    lost_state = (sim_state() or {}).get("sms")
    keep("role-lost", f"SMS role {role_holder('SMS')}; row {rows.get('simSms')}; state {lost_state}")
    close_push_check()
    adb("shell", "cmd", "role", "add-role-holder", "android.app.role.SMS", APP, check=False)
    time.sleep(2)
    again = push_check()
    close_push_check()
    note = f"lost: row {rows.get('simSms')}, state {lost_state}; given back: row {again.get('simSms')}"
    ok = (lost_state or {}).get("lost") is True and "Another app" in (rows.get("simSms") or {}).get("caption", "") and (again.get("simSms") or {}).get("ok")
    (passed if ok else differs)("role-lost", note)


# ---- SIM sync ----


def desktop_rooms():
    desktop_ready()
    return desktop.evaluate("""moqui.request('/apps/BasicComms/Chat/chatData').then((r) => r.json.roomList.map((x) => ({ id: x.chatRoomId,
        name: x.roomName, type: x.roomTypeEnumId, last: x.lastEventSeq, unread: x.unreadCount,
        networks: (x.bridgeNetworks || []).map((b) => b.network).join(), notConnected: !!x.notConnected })))""") or []


def synced_room(number):
    room = next((r for r in desktop_rooms() if r["name"] == number and "sim" in r["networks"]), None)
    if not room:
        fail(f"no synced room of {number} on the desktop: {desktop_rooms()}")
    return room


def desktop_send(room_id, text):
    got = desktop.evaluate(f"""moqui.request('/apps/BasicComms/Chat/send', {{ method: 'POST', params: {{ chatRoomId: {json.dumps(room_id)},
        body: {json.dumps('<p>' + text + '</p>')}, clientRef: moqui.chat.newClientRef() }} }}).then((r) => r.json || {{}}, (e) => ({{ __error: String(e.message || e.status || e) }}))""")
    if not isinstance(got, dict) or "__error" in got:
        fail(f"the desktop's send to {room_id}: {got}")
    return got


def desktop_messages(room_id, limit=60):
    return desktop.evaluate(f"""moqui.request('/apps/BasicComms/Chat/timeline', {{ params: {{ chatRoomId: {json.dumps(room_id)}, limit: {limit} }} }})
        .then((r) => ((r.json || {{}}).eventList || []).filter((e) => e.type === 'message').map((e) => ({{ seq: e.eventSeq, text: e.bodyText || '', sender: e.senderUserId }})))""") or []


def desktop_room_line(room_id):
    """The synced room's line on the desktop (WebrootChat's sim.line of its bridges) and its waiting deliveries."""
    return desktop.evaluate(f"""moqui.request('/apps/BasicComms/Chat/roomView', {{ params: {{ chatRoomId: {json.dumps(room_id)} }} }}).then((r) => {{
        const room = (r.json || {{}}).room || {{}}; const line = moqui.chat.sim.line(room.bridges);
        return {{ line: line ? line.full : null, bridges: room.bridges || null }}; }})""")


def ntfy_published():
    import urllib.request
    try:
        return json.load(urllib.request.urlopen(f"http://127.0.0.1:{opts.ntfy}/v1/stats", timeout=5)).get("messages")
    except OSError:
        return None


@step("sync-on")
def sync_on():
    """Texts on the server: the row's Turn on, the dialog naming the account, Turn on: the bridge made and the phone's
    threads imported as rooms on the desktop, each message once."""
    front()
    rows = push_check()
    if (rows.get("simSync") or {}).get("fixLabel") != "Turn on":
        fail(f"the sync row is not off: {rows.get('simSync')}")
    tap_row_fix("simSync")
    words = phone.wait("the dialog", "document.querySelector('.m-shell-sim-sync-on') && document.querySelector('.m-shell-sim-sync-on').innerText", 10)
    phone.evaluate("[...document.querySelectorAll('.m-shell-sim-sync-on button')].find((x) => x.innerText.trim() === 'Turn on').click()")
    phone.wait("the sync on", "moquiDesktop.sim.state().then((s) => !!(s.sms && s.sms.syncAccount))", 20)
    threads = (sim_call("threads") or {}).get("threads", [])
    deadline = time.time() + 90
    rooms = []
    while time.time() < deadline:
        rooms = desktop_rooms()
        if all(any(r["name"] == t["key"] for r in rooms) for t in threads):
            break
        time.sleep(3)
    counts = {}
    for t in threads:
        room = next((r for r in rooms if r["name"] == t["key"]), None)
        phone_count = len((sim_call("thread", {"threadId": t["threadId"], "limit": 200}) or {}).get("messages", []))
        counts[t["key"]] = {"phone": phone_count, "server": len(desktop_messages(room["id"], 200)) if room else None}
    state["sync_counts"] = counts
    note = f"the dialog: {words!r}; the phone's threads {[t['key'] for t in threads]}; the desktop's rooms {rooms}; messages {counts}"
    ok = all(c["server"] == c["phone"] for c in counts.values())
    (passed if ok else differs)("sync-on", note)
    close_push_check()


@step("sync-send")
def sync_send():
    """A text written on the desktop in a synced room, the app in the background: the server pushes a simSend (through
    the local ntfy server when --ntfy, else none: the take at the front), the phone takes it and sends it on its SIM, and
    the desktop's message is delivered."""
    room = synced_room("+1" + STRANGER)
    home()
    before = ntfy_published() if opts.ntfy else None
    text = f"From the desktop {stamp()}"
    sent = time.time()
    desktop_send(room["id"], text)
    row = wait_sms(STRANGER, text, 60 if opts.ntfy else 5, 2)
    took = round(time.time() - sent, 1) if row else None
    how = "a simSend push through the local ntfy server" if opts.ntfy and row else None
    if not row:
        front()
        row = wait_sms(STRANGER, text, 30, 2)
        took = round(time.time() - sent, 1) if row else None
        how = "the take at the front"
    after = ntfy_published() if opts.ntfy else None
    note = (f"the desktop's text in {room}: the SIM's sent row {row} after {took} s, by {how}; ntfy messages {before} -> {after}; "
            f"the room's line {desktop_room_line(room['id'])}")
    ok = row is not None and (how != "the take at the front" or not opts.ntfy)
    (passed if ok else differs)("sync-send", note)


@step("sync-waiting")
def sync_waiting():
    """The phone off (the app force-stopped: no push reaches it, nothing takes): a text written on the desktop waits, and
    after 2 minutes the room's line says "Waiting for your phone"; the app opened again, it takes and sends it."""
    room = synced_room("+1" + STRANGER)
    adb("shell", "am", "force-stop", APP, check=False)
    text = f"While the phone is off {stamp()}"
    desktop_send(room["id"], text)
    line = None
    deadline = time.time() + 200
    while time.time() < deadline:
        line = desktop_room_line(room["id"])
        if line and line.get("line"):
            break
        time.sleep(10)
    waited = None if not (line and line.get("line")) else "Waiting for your phone" in line["line"]
    desktop_shot = os.path.join(opts.evidence, f"sync-waiting-desktop-{stamp()}.png")
    desktop.evaluate(f"moqui.webrootVue.setUrl('/qapps/BasicComms/Chat?chatRoomId={room['id']}')")
    time.sleep(3)
    desktop.screenshot(desktop_shot)
    w.start_app()
    row = wait_sms(STRANGER, text, 60, 2)
    note = f"the room's line with the phone off: {line}; the desktop: {desktop_shot}; opened again, the SIM's row {row}"
    (passed if waited and row else differs)("sync-waiting", note)


@step("sync-read")
def sync_read():
    """A text from the network notified on the phone; the synced room read on the desktop: the phone's SIM notification
    goes (the server sends the phone the room's clear, naming the room's key, which the app hands its SIM texts)."""
    room = synced_room("+1" + STRANGER)
    home()
    text = f"Read me elsewhere {stamp()}"
    emu("sms", "send", STRANGER, text)
    if not sim_notification(re.escape(text), 20):
        fail("no notification of the text")
    deadline = time.time() + 60
    while time.time() < deadline and not any(text in m["text"] for m in desktop_messages(room["id"], 10)):
        time.sleep(2)
    desktop.evaluate(f"moqui.request('/apps/BasicComms/Chat/markRead', {{ method: 'POST', params: {{ chatRoomId: {json.dumps(room['id'])} }} }}).then(() => true, (e) => String(e.status || e))")
    read_at = time.time()
    gone = None
    while time.time() - read_at < 20:
        if not sim_notification(re.escape(text)):
            gone = round(time.time() - read_at, 1)
            break
        time.sleep(0.5)
    rooms = {r["id"]: r for r in desktop_rooms()}
    note = f"the room on the desktop {rooms.get(room['id'])}; the phone's notification gone after {gone} s"
    (passed if gone is not None else differs)("sync-read", note)


@step("sync-import")
def sync_import():
    """The import run again from the check's "Texts on the server" row (Import again): it says the import started, and
    each synced room keeps its messages once, no duplicates."""
    before = {r["name"]: len(desktop_messages(r["id"], 200)) for r in desktop_rooms() if "sim" in r["networks"]}
    front()
    push_check()
    clicked = phone.evaluate("(() => { const b = document.querySelector('.m-shell-push-row[data-check=simSync] .m-shell-push-more'); if (b) b.click(); return b ? b.innerText.trim() : null; })()")
    said = phone.wait("the import's notice", "(() => { const n = [...document.querySelectorAll('.q-notification')].map((x) => x.innerText).join(' | '); return n || null; })()", 15)
    close_push_check()
    time.sleep(30)
    after = {r["name"]: len(desktop_messages(r["id"], 200)) for r in desktop_rooms() if "sim" in r["networks"]}
    note = f"the row's button {clicked!r}, its notice {said!r}; messages per room before {before}, after {after}"
    (passed if clicked == "Import again" and "again" in (said or "") and before == after and before else differs)("sync-import", note)


@step("sms-uncertain")
def sms_uncertain():
    """A desktop text the phone was sending when its process was killed (`run-as kill -9` as soon as the state file
    marks it sending, before Android's sent intent): at the next start it is answered uncertain, never sent again, and
    the desktop says "Your phone may not have sent it"."""
    room = synced_room("+1" + STRANGER)
    adb("shell", "am", "force-stop", APP, check=False)
    text = f"Cut off while sending {stamp()}"
    desktop_send(room["id"], text)
    adb("shell", "am", "start", "-n", f"{APP}/org.moqui.mobile.MainActivity", check=False)
    killed = None
    deadline = time.time() + 40
    while time.time() < deadline and killed is None:
        raw = adb("shell", "run-as", APP, "cat", "client/sim-sms/state.json", check=False)
        if re.search(r'"sending":\{"d:', raw):
            killed = w.kill_app() or "?"
            break
    rows_after_kill = [r for r in sms_rows(STRANGER, 10) if text in (r.get("body") or "")]
    time.sleep(3)
    w.start_app()
    time.sleep(10)
    delivery = desktop.evaluate(f"""moqui.request('/apps/BasicComms/Chat/timeline', {{ params: {{ chatRoomId: {json.dumps(room['id'])}, limit: 10 }} }})
        .then((r) => ((r.json || {{}}).eventList || []).filter((e) => (e.bodyText || '').includes({json.dumps(text)})).map((e) => e.delivery || null))""")
    rows = [r for r in sms_rows(STRANGER, 10) if text in (r.get("body") or "")]
    destinations = [d for one in (delivery or []) if one for d in (one.get("destinations") or [])]
    said = desktop.evaluate(f"({json.dumps(destinations)}).map((d) => moqui.chat.sim.deliveryText(d, false)).filter(Boolean)")
    note = (f"killed {killed} while sending; the provider's rows then {rows_after_kill}, after the start {rows}; the delivery "
            f"{delivery}; the desktop says {said}")
    if killed is None:
        fail("the send was not seen marked sending (the take never came, or it was too quick to catch): " + note)
    states = [d.get("state") for d in destinations]
    (passed if "uncertain" in states and len(rows) <= 1 else differs)("sms-uncertain", note)


# ---- calls on the SIM ----


def telecom_state():
    """Telecom's live calls (`dumpsys telecom`): each one's state, and the audio state's route and mute."""
    dump = adb("shell", "dumpsys", "telecom", check=False)
    head = dump.split("Historical Calls")[0] if "Historical Calls" in dump else dump
    calls = re.findall(r"\[Call id=(TC@\d+), state=(\w+)", head)
    audio = adb("shell", "dumpsys", "audio", check=False)
    muted = re.search(r"mic mute .*?from system=(\w+)", audio)
    device = re.search(r"Active communication device: .*?type:(\w+)", audio)
    return {"calls": list(dict.fromkeys(calls)), "muted": muted.group(1) if muted else None, "route": device.group(1) if device else None}


def call_screen(timeout=15):
    """The carrier call screen (SimCallActivity) in front, its words."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        resumed = re.search(r"topResumedActivity=\S+ \S+ (\S+)", adb("shell", "dumpsys", "activity", "activities", check=False))
        if resumed and "SimCallActivity" in resumed.group(1):
            return [n["text"] for n in screen_nodes() if n["package"] == APP and n["text"]]
        time.sleep(0.5)
    return None


def emu_call(number):
    CALLERS.append(number)
    return emu("gsm", "call", number)


def resumed_activity():
    found = re.search(r"topResumedActivity=\S+ \S+ (\S+)", adb("shell", "dumpsys", "activity", "activities", check=False))
    return found.group(1) if found else None


# the shell's Dialer's Call (its last button reading Call, not Hide my number)
DIALER_CALL = ("(() => { const b = [...document.querySelectorAll('.q-page-container button')].find((x) => x.innerText.trim().endsWith('Call')"
               " && !x.innerText.includes('number')); if (b) b.click(); return !!b; })()")


def ring(number):
    """A call from the network to the phone (`adb emu gsm call`): the ring screen opened from its notification when the
    phone is unlocked (a heads-up), or over the lock screen by itself."""
    emu_call(number)
    time.sleep(2)
    shown = call_screen(3)
    for attempt in range(4):
        if shown is not None:
            break
        # the heads-up (unlocked), else the shade: its notification's body opens the ring screen
        if attempt:
            open_shade()
        node = node_with(screen_nodes(), r"^Incoming call$")
        if node:
            tap(node)
            time.sleep(1.5)
        # the shade keeps the focus (and uiautomator dumps it) until it is collapsed
        close_shade()
        shown = call_screen(4)
    return shown


def tap_call(label, timeout=10):
    node = wait_node(f"the call screen's {label}", rf"^{re.escape(label)}$", timeout, package=APP)
    tap(node)
    time.sleep(1.5)


def gsm_state(number=None):
    """The state of the phone's one live call, or of its first (Telecom: ACTIVE, ON_HOLD, RINGING, DIALING)."""
    calls = gsm_calls()
    return calls[0][1] if calls else None


def call_log(limit=5):
    return content_rows("content://call_log/calls", ["number", "type", "duration", "new", "date"], None, "date DESC")[:limit]


@step("call-reply-text")
def call_reply_text():
    """A call declined with a text: the ring screen's Reply with a text, a ready message: the call rejected and the text
    sent to the caller by the app (Telecom's RESPOND_VIA_MESSAGE to SimRespondService)."""
    gsm_clear()
    home()
    words = ring(STRANGER)
    if words is None:
        fail("no ring screen")
    tap_call("Reply with a text")
    choices = [n["text"] for n in screen_nodes() if n["text"]]
    android_button(r"^I'll call you right back\.$")
    row = wait_sms(STRANGER, "I'll call you right back.", 20, 2)
    time.sleep(2)
    note = f"the ring screen {words}; the replies {choices}; the call {gsm_calls()}; the text's row {row}; the call log {call_log(2)}"
    (passed if row and not gsm_calls() else differs)("call-reply-text", note)


@step("call-in-locked")
def call_in_locked():
    """A call on a PIN-locked phone: the ring screen over the lock screen by itself (full-screen), Answer (the call
    active on the network), the caller's hang-up (the screen ends); a second ring declined (the caller hears it end)."""
    gsm_clear()
    adb("shell", "locksettings", "set-pin", "1111", check=False)
    try:
        w.lock_phone()
        emu_call(STRANGER)
        words = call_screen(15)
        locked_then = w.locked()
        folder = keep("call-in-locked-ring", f"the ring on the locked phone: {words}; locked {locked_then}; {telecom_state()}")
        if words is None:
            fail("no ring screen over the lock screen")
        tap_call("Answer")
        time.sleep(2)
        answered = {"network": gsm_state(STRANGER), "telecom": telecom_state(), "screen": [n["text"] for n in screen_nodes() if n["package"] == APP and n["text"]]}
        keep("call-in-locked-answered", json.dumps(answered))
        emu("gsm", "cancel", STRANGER)
        time.sleep(3)
        ended = {"network": gsm_calls(), "telecom": telecom_state(), "focus": w.focus_window()}
        emu_call(FRIEND)
        call_screen(15)
        tap_call("Decline")
        time.sleep(2)
        declined = {"network": gsm_calls(), "telecom": telecom_state(), "log": call_log(2)}
        note = f"ring {words} ({folder}); answered {answered}; the caller hung up: {ended}; declined: {declined}"
        ok = answered["network"] == "ACTIVE" and not ended["network"] and not declined["network"]
        (passed if ok else differs)("call-in-locked", note)
    finally:
        adb("shell", "locksettings", "clear", "--old", "1111", check=False)
        gsm_clear()


@step("call-controls")
def call_controls():
    """In a call: Mute (Telecom's mute), Keypad and a key (its tone, Telecom's DTMF), Speaker (the route), Hold (the
    network's call held) and Resume."""
    gsm_clear()
    home()
    if ring(STRANGER) is None:
        fail("no ring screen")
    tap_call("Answer")
    out = {"answered": telecom_state()}
    tap_call("Mute")
    out["muted"] = telecom_state()
    tap_call("Mute")
    out["unmuted"] = telecom_state()
    adb("logcat", "-c", check=False)
    tap_call("Keypad")
    tap_call("5")
    out["keypad"] = [n["text"] for n in screen_nodes() if n["package"] == APP and n["text"]][:4]
    out["dtmf"] = [l for l in adb("logcat", "-d", check=False).splitlines() if re.search(r"DTMF|playDtmf", l, re.I)][:4]
    tap_call("Hide keypad")
    route = next((n for n in screen_nodes() if n["package"] == APP and n["text"] in ("Phone", "Speaker", "Headset", "Bluetooth")), None)
    out["route button"] = route["text"] if route else None
    if route:
        tap(route)
        time.sleep(1.5)
    after = next((n for n in screen_nodes() if n["package"] == APP and n["text"] in ("Phone", "Speaker", "Headset", "Bluetooth")), None)
    out["route button after"] = after["text"] if after else None
    out["speaker"] = telecom_state()
    # the emulator has one output for calls (its speaker): no route button, or one that changes nothing, is noted, not failed
    out["route checkable"] = bool(route) 
    tap_call("Hold")
    out["held"] = {"network": gsm_state(STRANGER), "telecom": telecom_state()}
    keep("call-controls-held", json.dumps(out["held"]))
    tap_call("Resume")
    out["resumed"] = {"network": gsm_state(STRANGER), "telecom": telecom_state()}
    tap_call("End")
    time.sleep(2)
    out["ended"] = gsm_calls()
    ok = (out["muted"]["muted"] == "true" and out["unmuted"]["muted"] == "false" 
          and out["held"]["network"] == "ON_HOLD" and out["resumed"]["network"] == "ACTIVE" and not out["ended"])
    (passed if ok else differs)("call-controls", json.dumps(out))
    gsm_clear()


@step("call-second")
def call_second():
    """A second call during one. In: a call from the network during a call (the emulator's network does not deliver it:
    noted). Out: Add call (the first held by Telecom), the second number dialed from the shell's Dialer, answered by the
    network; Swap; Merge where the network offers it, after which the screen shows the conference (its parts listed, no
    Merge again) and End ends it whole."""
    gsm_clear()
    home()
    if ring(STRANGER) is None:
        fail("no ring screen")
    tap_call("Answer")
    emu_call(FRIEND)
    time.sleep(4)
    out = {"incoming during the call": telecom_state()["calls"]}
    tap_call("Add call")
    time.sleep(2)
    second = "6505557777"
    # the app's keypad (DIAL with no number), the number typed: its Call hands it to the shell's Dialer (an account is
    # signed in), whose Call places it on the SIM
    out["add call opens"] = resumed_activity()
    for digit in second:
        tap(wait_node(f"the keypad's {digit}", rf"^{digit}(\n|$)", 5, package=APP))
    tap_call("Call")
    time.sleep(3)
    phone.connect()
    out["dialer"] = page_text()[:200]
    phone.evaluate(DIALER_CALL)
    CALLERS.append(second)
    time.sleep(4)
    call_screen(8)
    out["two calls"] = telecom_state()["calls"]
    screen = [n["text"] for n in screen_nodes() if n["package"] == APP and n["text"]]
    out["controls"] = screen
    keep("call-second-two", json.dumps(out))
    if "Swap" in screen:
        tap_call("Swap")
        out["swapped"] = telecom_state()["calls"]
    merge_ok = True
    if "Merge" in [n["text"] for n in screen_nodes() if n["package"] == APP]:
        tap_call("Merge")
        time.sleep(2)
        out["merged"] = telecom_state()["calls"]
        # Telecom's conference, one call on the screen with its parts listed: no Merge again; Swap only where the
        # conference's own capabilities offer it; End ends it whole
        after = call_screen(5) or []
        out["after merge"] = after
        keep("call-second-merged", json.dumps(out))
        if "Swap" in after:
            tap_call("Swap")
            out["swapped after merge"] = telecom_state()["calls"]
        tap_call("End")
        time.sleep(3)
        out["after end"] = telecom_state()["calls"]
        merge_ok = "Conference call" in after and "Merge" not in after and not out["after end"]
    keep("call-second-after", json.dumps(out))
    gsm_clear()
    states = [st for _, st in out["two calls"]]
    swapped = [st for _, st in out.get("swapped", [])]
    ok = "ACTIVE" in states and "ON_HOLD" in states and swapped and out["two calls"] != out.get("swapped") and merge_ok
    (passed if ok else differs)("call-second", json.dumps(out))


@step("call-out")
def call_out():
    """A call out on the SIM from the shell's Dialer (an account signed in): the number typed, Call on its SIM line: the
    carrier call screen dialing, then active (the emulator's network answers), ended; the number never an emergency
    number."""
    gsm_clear()
    number = "6505557777"
    front()
    shell_go("/qapps/Comms/Calls/Dialer")
    phone.wait("the Dialer", "!!document.querySelector('.q-page-container input')", 20)
    phone.insert(".q-page-container input", number)
    time.sleep(1)
    line = phone.evaluate("(document.querySelector('.q-page-container').innerText.match(/Call on\\s*([^\\n]*\\n[^\\n]*)/) || [])[1] || null")
    phone.evaluate(DIALER_CALL)
    CALLERS.append(number)
    time.sleep(2)
    dialing = {"telecom": telecom_state()["calls"], "screen": resumed_activity()}
    deadline = time.time() + 20
    while time.time() < deadline and gsm_state() != "ACTIVE":
        time.sleep(1)
    active = gsm_state()
    keep("call-out-active", json.dumps({"dialing": dialing, "active": active}))
    gsm_clear()
    note = f"the Dialer's line {line!r}; placed: {dialing}; then {active}; the log {call_log(1)}"
    (passed if active == "ACTIVE" and "SimCallActivity" in str(dialing["screen"]) else differs)("call-out", note)


@step("call-voicemail")
def call_voicemail():
    """The shell's Dialer (an account signed in): a long 1 (a touch held on the key) calls the SIM's voicemail through
    the host (`sim_dial` with `voicemail`): a call out on the SIM to its voicemail number, or the Dialer says the SIM has
    none; it types nothing, and a tap on 1 types 1."""
    gsm_clear()
    front()
    shell_go("/qapps/Comms/Calls/Dialer")
    phone.wait("the Dialer's voicemail key", "!!document.querySelector('.m-dialer-voicemail')", 20)
    dismiss_offers(5)
    key = wait_node("the keypad's 1 with voicemail", r"^1, hold for voicemail$", 10, package=APP)
    adb("logcat", "-c", check=False)
    adb("shell", "input", "swipe", str(key["x"]), str(key["y"]), str(key["x"]), str(key["y"]), "1200")
    time.sleep(3)
    placed = {"telecom": telecom_state()["calls"], "screen": resumed_activity(),
              "typed": phone.evaluate("document.querySelector('.q-page-container input').value") if phone.ws else None,
              "none": phone.evaluate("document.body.innerText.includes('This SIM has no voicemail number')") if phone.ws else None}
    log = adb("logcat", "-d", "-s", "moqui-phone", check=False)
    placed["log"] = [line.split(": ", 1)[-1] for line in log.splitlines() if "voicemail" in line or "went on a SIM" in line][:5]
    keep("call-voicemail", json.dumps(placed))
    gsm_clear()
    front()
    tap(wait_node("the keypad's 1", r"^1, hold for voicemail$", 10, package=APP))
    time.sleep(1)
    typed = phone.evaluate("document.querySelector('.q-page-container input').value")
    # the emulator's network ends a call to its voicemail number at once (DIALING, then a remote NORMAL disconnect), so
    # a call the app placed on the SIM counts though Telecom holds none 3 s later
    went = bool(placed["telecom"]) or "A call went on a SIM" in placed["log"]
    ok = (went or placed["none"] is True) and placed["typed"] == "" and typed == "1"
    (passed if ok else differs)("call-voicemail", json.dumps({"long 1": placed, "tap types": typed}))


@step("call-keypad")
def call_keypad():
    """Android's DIAL with no account signed in: the app's own keypad (SimDialActivity), a number typed and Call: the
    call goes out on the SIM. Signs the account out: run it last."""
    gsm_clear()
    number = "6505558888"
    adb("shell", "am", "start", "-a", "android.intent.action.DIAL", check=False)
    time.sleep(2)
    with_account = {"focus": w.focus_window(), "page": phone.evaluate("location.href") if phone.ws else None}
    keep("call-keypad-signed-in", json.dumps(with_account))
    w.to_shell()
    phone.evaluate("moquiDesktop.signOut().then(() => true, (e) => String(e))")
    time.sleep(3)
    home()
    adb("shell", "am", "start", "-a", "android.intent.action.DIAL", check=False)
    time.sleep(2)
    keypad = {"focus": w.focus_window(), "screen": [n["text"] or n["desc"] for n in screen_nodes() if n["package"] == APP][:30]}
    for digit in number:
        tap(wait_node(f"the keypad's {digit}", rf"^{digit}(\n|$)", 5, package=APP))
    tap_call("Call")
    time.sleep(3)
    dialing = {"network": gsm_calls(), "telecom": telecom_state()}
    CALLERS.append(number)
    # the emulator's network answers a call out by itself
    deadline = time.time() + 20
    while time.time() < deadline and gsm_state() != "ACTIVE":
        time.sleep(1)
    active = gsm_state(number)
    keep("call-keypad-active", json.dumps({"keypad": keypad, "dialing": dialing, "active": active}))
    gsm_clear()
    (passed if active == "ACTIVE" else differs)("call-keypad", json.dumps({"with an account": with_account, "keypad": keypad, "dialing": dialing, "active": active}))


# ---- screening and Recents ----


def desktop_call_handling(op, **params):
    desktop_ready()
    form = {"op": op, **params}
    return desktop.evaluate(f"moqui.request('/apps/BasicComms/Settings/CallHandling/change', {{ method: 'POST', params: {json.dumps(form)} }}).then((r) => r.json, (e) => ({{ __error: String(e.status || e) }}))")


def refresh_screening():
    """The Blocked list's copy fetched again: at the process's start (the front's refresh comes at most every 10
    minutes), so the app's process is ended and the app opened."""
    home()
    w.kill_app()
    time.sleep(1)
    front()
    time.sleep(5)


def ring_outcome(number, wait=6):
    """A call from `number`: whether it rang (the ring's notification or screen), was silenced or was refused, from
    Telecom's log and the call log."""
    adb("logcat", "-c", check=False)
    emu_call(number)
    time.sleep(wait)
    log = adb("logcat", "-d", check=False)
    screening = [l.split("Telecom", 1)[-1][:220] for l in log.splitlines() if "SCREENING_COMPLETED" in l or "FILTERING_COMPLETED" in l][:2]
    ringing = any(n["tag"] != "sim" and "call" in (n["channel"] or "") for n in notifications())
    live = gsm_calls()
    gsm_clear()
    time.sleep(1)
    # the call's own events in Telecom (the newest call): a silenced one has SKIP_RINGING (Silent ringing requested) and
    # its missed reason css_silenced, which the screening's result line does not show
    dump = adb("shell", "dumpsys", "telecom", check=False)
    ids = [int(n) for n in re.findall(r"\n\s*CallTC@(\d+) \[", dump)]
    events = ""
    if ids:
        newest = max(ids)
        events = dump.split(f"CallTC@{newest} [", 1)[1].split("Timings", 1)[0]
    silenced = "Silent ringing requested" in events
    return {"screening": screening, "ring notification": ringing, "silenced": silenced, "network after": live, "log": call_log(1)}


@step("screen-blocked")
def screen_blocked():
    """A call from the Blocked number and from a number under the Blocked prefix: refused before it rings and logged as
    blocked; a call from another number rings."""
    gsm_clear()
    refresh_screening()
    out = {number: ring_outcome(number) for number in (BLOCKED, BLOCKED_PREFIXED, STRANGER)}
    blocked = lambda o: (o["log"] and o["log"][0].get("type") == "6") or any("Block" in s or "block" in s for s in o["screening"])
    ok = blocked(out[BLOCKED]) and blocked(out[BLOCKED_PREFIXED]) and not blocked(out[STRANGER])
    (passed if ok else differs)("screen-blocked", json.dumps(out))


@step("screen-silence")
def screen_silence():
    """Silence unknown callers turned on from the desktop: a call from a number in no contact and not in the call log
    rings silently; from a contact (added to the phone's contacts) normally; turned off again."""
    gsm_clear()
    adb("shell", "content", "insert", "--uri", "content://com.android.contacts/raw_contacts", "--bind", "account_type:n:", "--bind", "account_name:n:", check=False)
    raw = content_rows("content://com.android.contacts/raw_contacts", ["_id"], None, "_id DESC")[:1]
    if raw:
        rid = raw[0]["_id"]
        adb("shell", "content", "insert", "--uri", "content://com.android.contacts/data", "--bind", f"raw_contact_id:i:{rid}",
            "--bind", "mimetype:s:vnd.android.cursor.item/name", "--bind", shlex.quote(f"data1:s:{FRIEND_NAME}"), check=False)
        adb("shell", "content", "insert", "--uri", "content://com.android.contacts/data", "--bind", f"raw_contact_id:i:{rid}",
            "--bind", "mimetype:s:vnd.android.cursor.item/phone_v2", "--bind", f"data1:s:{FRIEND}", "--bind", "data2:i:2", check=False)
    turned = desktop_call_handling("settings", silenceUnknown="Y")
    refresh_screening()
    try:
        # unknown: in no contact and never in the call log (the walk's STRANGER has called: known by the log's 90 days)
        fresh = f"650555{2000 + int(time.time()) % 5000:04d}"
        out = {"setting": (turned or {}).get("settings"), "unknown number": fresh, "unknown": ring_outcome(fresh), "contact": ring_outcome(FRIEND)}
    finally:
        desktop_call_handling("settings", silenceUnknown="N")
        refresh_screening()
    silenced = lambda o: o["silenced"]
    ok = silenced(out["unknown"]) and not silenced(out["contact"])
    (passed if ok else differs)("screen-silence", json.dumps(out))


@step("screen-desktop")
def screen_desktop():
    """A number blocked on the desktop (Settings, Call handling): after the refresh (the app to the front) its call is
    refused; taken off again."""
    gsm_clear()
    added = desktop_call_handling("blockNumber", phoneNumber="+1" + DESKTOP_BLOCKED)
    refresh_screening()
    try:
        out = {"blocked": added, "call": ring_outcome(DESKTOP_BLOCKED)}
    finally:
        desktop_call_handling("unblockNumber", phoneNumber="+1" + DESKTOP_BLOCKED)
    o = out["call"]
    ok = (o["log"] and o["log"][0].get("type") == "6") or any("lock" in s for s in o["screening"])
    (passed if ok else differs)("screen-desktop", json.dumps(out))


@step("recents")
def recents():
    """The Dialer's Recents: the SIM's calls of the walk (in, out, missed, rejected, blocked) by time with the server's
    calls, and the missed calls marked seen once Recents shows."""
    front()
    before = sim_call("callLog", {"limit": 20})
    shell_go("/qapps/Comms/Chat")  # away first: Recents loads (and marks the missed calls seen) as the Dialer opens
    time.sleep(2)
    shell_go("/qapps/Comms/Calls/Dialer")
    time.sleep(4)
    page = page_text()
    after_log = call_log(10)
    note = f"sim.callLog: {json.dumps(before)[:1500]}; the Dialer: {page[:800]!r}; the phone's call log after (new): {after_log}"
    ok = bool((before or {}).get("calls") if isinstance(before, dict) else before) and all(r.get("new") != "1" for r in after_log if r.get("type") == "3")
    (passed if ok else differs)("recents", note)


def run():
    chosen = [s.strip() for s in opts.steps.split(",") if s.strip()] or list(STEPS)
    unknown = [s for s in chosen if s not in STEPS]
    if unknown:
        raise SystemExit(f"unknown steps {unknown}: {', '.join(STEPS)}")
    for name in chosen:
        w.run_step(name, STEPS[name], opts.keep_going)
    failed = w.summary()
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(run())
