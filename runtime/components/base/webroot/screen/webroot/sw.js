/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
/*
 * The service worker of the /qapps PWA (plans/archive/Comms-Framework.md §7.2 P0). Served uncached at the site root
 * (screen/static_files.rs), registered by js/WebrootPush.js.
 *
 * Caching: only versioned shell assets, which never change at a URL: a file under /libs/, or a static file (by its
 * extension) with a `v` parameter the server says names its content (`immutable`), sent with no Authorization header
 * and answered whole, same-origin and `Cache-Control: public` (as the server marks its static files); a new version of a
 * file drops the copies of its other versions. Nothing else: no screen render, transition, /rest,
 * web script, download, socket or any response that depends on who is signed in, so a shared device keeps no private
 * page and an account switch shows nothing of the last user's (SEC-CLI-02).
 *
 * Push: a push shows a notification (a browser may revoke push from a worker that shows none). The payload has the
 * title, link, topic and tag of a notification, never its body. A chat push (kind message) has its room, sender, count
 * and, when the server put one in, a snippet: the title and body are built from them, and it is acknowledged
 * (/qapps/ackClientPush). A clear (kind clear: the room was read on another device) closes the room's notifications
 * (its tag) and shows nothing; it is sent at normal urgency and only after a push of the room was shown. A click
 * focuses an open window and takes it to the link, or opens one. Push is a hint: the notification list is the
 * server's, and the page reads it again when it comes back.
 */
// v2: the narrower rule of SEC-CLI-02; activating it drops what v1 kept
// v3: a ?v= is the file's content version; activating it drops v2's copies under server-start versions
const CACHE = "moqui-shell-v3"

self.addEventListener("install", () => self.skipWaiting())

self.addEventListener("activate", event => {
    event.waitUntil(
        caches
            .keys()
            .then(names => Promise.all(names.filter(name => name !== CACHE).map(name => caches.delete(name))))
            .then(() => self.clients.claim())
    )
})

// A static file by its name: script, style, source map, font, image or wasm (no data, page or document type).
const STATIC_FILE = /\.(?:m?js|css|map|woff2?|ttf|otf|eot|png|jpe?g|gif|webp|avif|svg|ico|wasm)$/i
// Paths whose answers are a signed-in user's whatever their name.
const DYNAMIC_PREFIXES = ["/rest/", "/rpc/", "/apps/", "/qapps/", "/dav/", "/git/", "/xmpp-upload/", "/s/", "/u/", "/r/"]

function cacheable(request, origin = self.location.origin) {
    if (request.method !== "GET" || request.headers.has("Authorization")) return false
    const url = new URL(request.url)
    if (url.origin !== origin) return false
    const path = url.pathname
    if (path.startsWith("/libs/")) return true
    if (DYNAMIC_PREFIXES.some(prefix => path.startsWith(prefix))) return false
    return url.searchParams.has("v") && STATIC_FILE.test(path)
}

// Only a whole, same-origin answer the server marked public is kept.
function keepable(response) {
    const control = response.headers.get("Cache-Control") || ""
    return (
        response.ok &&
        response.status === 200 &&
        response.type === "basic" &&
        /\bpublic\b/i.test(control) &&
        !/private|no-store|no-cache/i.test(control)
    )
}

// A versioned URL is kept only when the server said its v names the file's content (immutable): another v (one asked
// before an upgrade reached the server, a later load's page version) would keep bytes it does not name.
function keepableFor(request, response) {
    if (!keepable(response)) return false
    return !new URL(request.url).searchParams.has("v") || /\bimmutable\b/i.test(response.headers.get("Cache-Control") || "")
}

// The cached copies of the same file under another v (the URLs of cache keys), which the version just kept replaces, so
// the cache holds one version of a file rather than one per release.
function otherVersions(keys, url) {
    const kept = new URL(url)
    return keys.filter(key => {
        const other = new URL(key)
        return other.origin === kept.origin && other.pathname === kept.pathname && other.search !== kept.search
    })
}

self.addEventListener("fetch", event => {
    const request = event.request
    if (!cacheable(request)) return
    event.respondWith(
        caches.open(CACHE).then(cache =>
            cache.match(request).then(
                found =>
                    found ||
                    fetch(request).then(response => {
                        if (keepableFor(request, response)) {
                            cache.put(request, response.clone())
                            if (new URL(request.url).searchParams.has("v"))
                                cache
                                    .keys()
                                    .then(keys =>
                                        Promise.all(otherVersions(keys.map(key => key.url), request.url).map(url => cache.delete(url)))
                                    )
                                    .catch(() => null)
                        }
                        return response
                    })
            )
        )
    )
})

// A chat push's title and body from its fields (plans/archive/Comms-Messaging.md §7.3, Chat push): the room and sender, the
// snippet when the server put one in (a plain room, previews on), and how many messages it stands for.
function chatTitle(data) {
    const sender = data.senderName || ""
    const place = data.roomName || sender
    if (data.call === "missed") return "Missed call" + (place ? " · " + place : "")
    if (data.call === "voicemail") return "Voicemail" + (place ? " · " + place : "")
    if (Number(data.count) > 1) return data.count + " new messages" + (place ? " · " + place : "")
    return data.roomName && !data.direct ? sender + " · " + data.roomName : sender || data.title || "New message"
}

// The server counts what the device showed (System, Push Health). The worker has no session token: the transition takes
// a push id alone, counts only the signed-in user's own push, and a failure changes nothing for the person.
function ack(ackId) {
    if (!ackId) return Promise.resolve()
    return fetch("/qapps/ackClientPush", {
        method: "POST",
        credentials: "same-origin",
        headers: {"Content-Type": "application/x-www-form-urlencoded"},
        body: "ackId=" + encodeURIComponent(ackId)
    }).catch(() => null)
}

// The notification of a push's payload: {title, options}. A text's one-time code (plans/archive/Comms-Messaging.md §18.3 phase 21)
// adds a Copy action where the browser shows actions; a worker cannot write the clipboard, so the action opens the
// message with copyCode=1, whose page copies it.
function notificationOf(data) {
    const chat = data.kind === "message"
    const title = chat ? chatTitle(data) : data.title || "New notification"
    const options = {
        body: chat ? data.snippet || (data.encrypted ? "New message" : "") : data.body || "",
        tag: data.tag || undefined,
        icon: "/images/pwa-icon-192.png",
        badge: "/images/pwa-icon-192.png",
        data: {link: data.link || "/qapps", topic: data.topic || ""}
    }
    const code = chat && data.otp && /^\d{4,8}$/.test(String(data.otp.code || "")) ? String(data.otp.code) : null
    if (code) {
        options.actions = [{action: "copy", title: "Copy " + code}]
        const link = data.link || "/qapps"
        options.data.copyLink = link + (link.includes("?") ? "&" : "?") + "eventSeq=" + encodeURIComponent(data.eventSeq || "") + "&copyCode=1"
    }
    return {title, options}
}

self.addEventListener("push", event => {
    let data = {}
    try {
        data = event.data ? event.data.json() : {}
    } catch (err) {
        data = {}
    }
    // a room read on another device: its notifications close, and nothing is shown
    if (data.kind === "clear") {
        event.waitUntil(
            self.registration
                .getNotifications(data.tag ? {tag: data.tag} : undefined)
                .then(shown => shown.forEach(notification => notification.close()))
        )
        return
    }
    const {title, options} = notificationOf(data)
    event.waitUntil(
        self.registration
            .showNotification(title, options)
            .then(() => (data.ackId ? ack(data.ackId) : null))
            .then(() =>
                // an open page refreshes its counts; the server's list is what it shows
                self.clients
                    .matchAll({type: "window", includeUncontrolled: true})
                    .then(windows => windows.forEach(client => client.postMessage({type: "moqui-push", topic: options.data.topic})))
            )
    )
})

function sameOriginLink(link) {
    try {
        const url = new URL(link || "/qapps", self.location.origin)
        return url.origin === self.location.origin ? url.href : new URL("/qapps", self.location.origin).href
    } catch (err) {
        return new URL("/qapps", self.location.origin).href
    }
}

self.addEventListener("notificationclick", event => {
    event.notification.close()
    const data = event.notification.data || {}
    // Copy (a code, phase 21): the message, opened to copy its code
    const target = sameOriginLink(event.action === "copy" && data.copyLink ? data.copyLink : data.link)
    event.waitUntil(
        self.clients.matchAll({type: "window", includeUncontrolled: true}).then(windows => {
            const open = windows.find(client => new URL(client.url).pathname.startsWith("/qapps")) || windows[0]
            if (open) return open.focus().then(client => (client && client.navigate ? client.navigate(target) : null))
            return self.clients.openWindow(target)
        })
    )
})

// The push service replaced or ended the subscription. A worker holds no session token to store a new one, so an open
// page subscribes again now, and any page does when it next loads (js/WebrootPush.js checks on each load).
self.addEventListener("pushsubscriptionchange", event => {
    event.waitUntil(
        self.clients
            .matchAll({type: "window", includeUncontrolled: true})
            .then(windows => windows.forEach(client => client.postMessage({type: "moqui-push-resubscribe"})))
    )
})
