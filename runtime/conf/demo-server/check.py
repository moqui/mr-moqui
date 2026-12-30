#!/usr/bin/env python3
"""Checks a demo server as a visitor would use it: the pages the web site links to, signed in as John Doe, the Shop, Smithy
and the Forum with no sign-in, and what must be off.
    ./check.py                                 the three hosts, through Cloudflare
    ./check.py --local 127.0.0.1:18444         a container here (DEMO_PORT=127.0.0.1:18444 ./reset.sh), any certificate
With --local and --address A it also browses as a visitor at the address A, for check-privacy.sh."""
import argparse
import http.client
import http.cookies
import json
import re
import ssl
import sys

APPS, SHOP, COMMUNITY = "demo.moqui.org", "demo-shop.moqui.org", "demo-community.moqui.org"
# the screens moqui.org links to, under /apps, where the server renders them whole, so one that is gone is a 404
SCREENS = [
    "AppList", "Comms/Inbox", "Insights/CalcGrid", "Commons/Home", "Sales/Home", "Sales/Orders",
    "Sales/Orders/OrderDetail?orderId=BOSS_WH_SO_SHIP", "Accounting/Home",
    "Accounting/Receivables/InvoiceDetail?invoiceId=BOSS_ACCT_INVOICE", "Warehouse/Home", "Warehouse/Inventory/Assets",
    "Projects/Home", "marble/dashboard", "marble/Shipment/ShipmentDetail?shipmentId=BOSS_WH_SHIP_OUT",
    "marble/Accounting/Invoice/EditInvoice?invoiceId=BOSS_ACCT_INVOICE", "marble/Asset/Asset/FindAsset",
    "marble/Order/FindOrder", "marble/Accounting/Payment/EditPayment?paymentId=BOSS_ACCT_PAY_VALIDATED",
    # John Doe is in no household, so of Household he has the page that makes one
    "village/Map", "village/Town", "Household/SetUp",
]
# the screens with a viewer of mr-three, by a text of the viewer: without mr-three the screen is there and the text is not
VIEWERS = {
    "Warehouse/Locations/BoxTypes": "Box types to scale", "Warehouse/Shipping/Pack?shipmentId=BOSS_WH_SHIP_BOXES": "How to pack",
    "Products/Products/Product360/Dimensions?productId=ZIZI_MX76": "Shipping size, to scale",
}
SHOP_PAGES = ["/", "/categories/ZIZI_OFFICE/office-supplies", "/products/ZIZI_MX76/pneumatic-memo-express", "/Cart"]
REPOSITORY = "/biziwork/memo-express"
COMMUNITY_PAGES = {
    "/": "memo-express", REPOSITORY: "Stand clear of the receiving tray", REPOSITORY + "/-/issues/1": "tracking number",
    REPOSITORY + "/-/merge-requests/1/changes": "What if I walk it over myself?", REPOSITORY + "/-/releases": "v1.0",
    REPOSITORY + "/-/docs": "loading dock", "/forum": "Capsule stuck between floors", "/members": "Biziwork",
}

args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
args.add_argument("--local", metavar="ADDRESS:PORT")
args.add_argument("--address", metavar="A")
args = args.parse_args()
tls = ssl.create_default_context()
if args.local:
    tls.check_hostname, tls.verify_mode = False, ssl.CERT_NONE
cookies, failed = {}, 0


def get(host, path, body=None, headers=None, method=None):
    """One request, no redirect followed: the status, the headers and the text."""
    connection = http.client.HTTPSConnection(args.local or host, timeout=40, context=tls)
    send = {"Host": host, "User-Agent": "Mozilla/5.0 (demo check)", **(headers or {})}
    if args.address:
        send["CF-Connecting-IP"] = args.address
    if cookies.get(host):
        send["Cookie"] = "; ".join(f"{k}={v}" for k, v in cookies[host].items())
    try:
        connection.request(method or ("POST" if body else "GET"), path, body, send)
        answer = connection.getresponse()
    except OSError as problem:
        return 0, {}, f"{host}: {problem}"
    for value in answer.headers.get_all("Set-Cookie") or []:
        for name, morsel in http.cookies.SimpleCookie(value).items():
            cookies.setdefault(host, {})[name] = morsel.value
    return answer.status, answer.headers, answer.read().decode("utf8", "replace")


def check(what, ok, found=""):
    global failed
    failed += not ok
    print(("ok      " if ok else "FAILED  ") + what + (f"  ({found})" if not ok else ""))


def title(text):
    found = re.search(r"<title>(.*?)</title>", text, re.S)
    return found.group(1).strip() if found else text[:80].strip()


status, headers, text = get(APPS, "/Login")
token = re.search(r'moquiSessionToken"[^>]*value="([^"]+)"', text)
token = token.group(1) if token else headers.get("X-CSRF-Token", "")
check("the login page, with Test Login", status == 200 and "Test Login" in text, status)
status, headers, text = get(APPS, "/rest/login", json.dumps({"username": "john.doe", "password": "moqui"}),
                      {"Content-Type": "application/json", "X-CSRF-Token": token, "Origin": f"https://{APPS}"})
check("john.doe signs in", status == 200 and '"loggedIn" : true' in text, f"{status} {text[:80]}")
api = {"Content-Type": "application/json", "X-CSRF-Token": headers.get("X-CSRF-Token") or token, "Origin": f"https://{APPS}"}
for screen in SCREENS:
    status, headers, text = get(APPS, "/apps/" + screen)
    # a screen that only the shell has sends there (CalcGrid)
    shell = status == 302 and headers.get("Location", "").endswith("/qapps/" + screen)
    check(screen, shell or status == 200 and "<title>" in text, f"{status} {headers.get('Location') or title(text)}")
for screen, shown in VIEWERS.items():
    status, _, text = get(APPS, "/apps/" + screen)
    check(f"{screen}, with its viewer", status == 200 and shown in text, f"{status} {title(text)}")
for page in SHOP_PAGES:
    status, _, text = get(SHOP, page)
    check(f"Shop {page}", status == 200 and "Biziwork Retail Store" in text, f"{status} {title(text)}")
for page, shown in COMMUNITY_PAGES.items():
    status, _, text = get(COMMUNITY, page)
    check(f"Community {page}", status == 200 and shown in text, f"{status} {title(text)}")
    check(f"Community {page} has no sign-in", "/account/" not in text)
# what a visitor types is refused, by the shortest way to a post's text (the demo component's README, The public sites)
TOPIC, TYPED = "Capsule stuck between floors", "Typed by a visitor"
status, _, text = get(COMMUNITY, "/forum")
post = re.search(r'"/forum/t/([\w-]+)/capsule-stuck', text)
check("a topic to try a change of", post, status)
if post:
    status, _, text = get(APPS, f"/rest/s1/mantle/parties/communicationEvents/{post[1]}", json.dumps({"subject": TYPED}), api, "PATCH")
    check("a visitor's own text in a post is refused", status == 400 and "public sites" in text, f"{status} {text[:200]}")
status, _, text = get(COMMUNITY, "/forum")
check("and does not show", TOPIC in text and TYPED not in text, status)
status, _, text = get(COMMUNITY, REPOSITORY + ".git/info/refs?service=git-upload-pack")
check("the repository can be cloned", status == 200 and "refs/heads/main" in text, status)
status, _, text = get(COMMUNITY, REPOSITORY + ".git/info/refs?service=git-receive-pack")
check("and not pushed to with no account", status == 401, status)
status, _, text = get(APPS, "/apps/tools/Service/ServiceRun")
check("Service Run is disabled", "This screen is disabled on this demo server" in text, status)
status, _, text = get(SHOP, "/Login")
check("the Shop's host has no staff sign-in", status == 404, status)
for page in ("/marketing/Subscribe", "/marketing/Event", "/billing/Invoices"):
    status, _, text = get(SHOP, page)
    check(f"the Shop's host has no {page}", status == 404, status)
for page in ("/Login", "/account/Login", "/rest/login", "/apps"):
    status, _, text = get(COMMUNITY, page)
    check(f"the Community's host has no {page}", status == 404, status)
if args.local:
    check("another host name is refused", get("example.com", "/Login")[0] == 421)
# the refusal is a log line that names who asked, where check-privacy.sh looks for the address
status, _, text = get(APPS, "/status")
check("the server's status is refused", status == 404, status)
status, _, text = get(APPS, "/apps/system/Visit/VisitList")
shown = {a for a in re.findall(r"\b(?:\d{1,3}\.){3}\d{1,3}\b", text) if not a.startswith(("172.", "127."))}
check("no visitor's address in Visits", status == 200 and "hidden" in text and not shown, f"{status} {len(shown)} shown")
print(f"{failed} failed" if failed else "all passed")
sys.exit(bool(failed))
