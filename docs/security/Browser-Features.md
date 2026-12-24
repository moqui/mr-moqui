# What the apps need of a browser

The security features of the browser that the framework's pages rely on, and what happens in a browser without one. It
holds for the shell (`/qapps`), the html pages and the public pages of the framework; an application with pages of its
own (MR PASS's shop) says what else they need. The apps are made for current Chrome, Edge, Firefox and Safari. No page asks a browser for its
version: a page warns or stops where it can tell that something it needs is missing, and the server makes its own check beside
each feature that a browser tells it nothing about.

## What a browser must have

| Feature | For | Without it |
| --- | --- | --- |
| HTTPS with TLS 1.2 or 1.3 | Everything. The server opens HTTPS alone unless plain HTTP is turned on (`webapp@http-listen-enabled`) | No connection |
| Cookies with the `__Host-` prefix, `Secure` and `HttpOnly` | The session, over https | A browser that refuses cookies cannot stay signed in: each request is a new session |
| JavaScript | The shell and the pages that say so | A line that the page needs JavaScript (`noscript`), on the public shell and the wall display; the shell stays empty. The html pages' text and links work |

## What a browser adds

The server sends these to every browser. One that does not know a header ignores it and the user sees no difference, so no page warns;
the last column is what still holds there.

| Feature | For | Without it |
| --- | --- | --- |
| HSTS (`Strict-Transport-Security`) | https on each later visit, for a year | The first request of a visit by an `http://` address can be read or changed on the way; there is no plain listener to answer it by default |
| Content Security Policy | No script, plugin or base address of another site; who may frame a page; a vault page with no inline script | Text is escaped or cleaned before it is in a page, as everywhere: the policy is the second line. `X-Frame-Options` says who may frame a page |
| `SameSite=Lax` cookies | Another site's request comes without the session | A write needs the session's token, which another site does not have |
| `Sec-Fetch-Site`, `Sec-Fetch-Dest` | A GET that changes something is refused when another site started it, or when a page loads it as an image or a script | `Referer` and `Accept` are read in their place. Over plain http a browser sends neither `Sec-Fetch` header, and a request that says nothing of where it comes from may be another site's: a sign-in started that way asks first (`web::may_be_another_sites`) |
| `X-Content-Type-Options: nosniff` | A file is read as the type it was sent as | A user's file is sent as an inert type or as a download, with a policy that sandboxes it |
| `Cross-Origin-Opener-Policy` | A site that opens a page here gets no handle on its window | Links out open with `noopener`; a page here can still be moved to another address by the one that opened it |
| `Cross-Origin-Resource-Policy` | What a signed-in user is answered shows in no page of another site | `SameSite=Lax` keeps the session off what another site's page loads, so the answer there is a stranger's |

## What single functions need

These are missing in an old browser, or on a page that is not over https or `localhost`, which has no Web Crypto.

| Function | Needs | Without it |
| --- | --- | --- |
| End-to-end encrypted chat | WebAssembly, IndexedDB, Web Crypto | The browser gets no crypto device: it reads and writes the rooms that are not encrypted, and starts a direct chat as one of those |
| End-to-end encrypted calls | Encoded transforms (`RTCRtpScriptTransform`), workers, Web Crypto | The browser is kept out of the call, with a notice of why; it never sends media in the clear instead |
| Vaults | WebAssembly, workers | The vault does not open: nothing is decrypted on the server in its place |
| Drafts kept in the browser | Web Crypto, IndexedDB: a draft is sealed with a key that no script can read | A draft is kept for the tab alone (`sessionStorage`) and goes with it |
| Location in a chat | Geolocation, https | The action is not offered |

The headers and their values are in the conf ([Attack-Surface-Web](Attack-Surface-Web.md)); the proofs that the server sends them are in
[V3](proofs/V3-Web-Frontend-Security.md).
