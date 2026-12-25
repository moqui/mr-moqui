# MR Moqui layouts and desktop printing

> Archived 2026-12-25: built, L1 to L7 and P1 to P5. No document has been printed on a real printer: those checks are in
> [Testing-Needed](../Testing-Needed.md#desktop-and-mobile-apps-for-v010), and the ideas not built in
> [Future-Plans](../Future-Plans.md#desktop-and-mobile-apps). Changed at the archiving: a PNG label goes to CUPS with
> `print-scaling=fit`, as with `none` the filters resampled it and altered a barcode's bars, and
> `scripts/check-windows-print.ps1` runs the Windows adapter in CI. Guides
> [Named layouts](../../docs/ui/Qvt-Client.md#named-layouts), [Saved layouts](../../docs/ui/Desktop-Client.md#saved-layouts)
> and [Direct shipment printing](../../crates/moqui-desktop/README.md#direct-shipment-printing).

2026-12-20 — Implementation and verification. The [release review](#what-the-release-showed) records the
starting point. See [implementation results](#implementation-results) for what landed and what still
needs a printer. The phase descriptions below retain the original sequence and design decisions.

Keep the main work area at a comfortable height on tall monitors. Leave room for a dashboard
above the editor and Terminal and Assist below it, then reclaim the space without losing that arrangement.
Replace QZ Tray with native printing so a packing station can send documents and labels to the right printers
as part of the same shipment workflow.

## In scope

- Remove the visible application footer, the gap above it and the application Site Map. Place the MR Moqui
  link in the existing `/qapps` user menu and a new small user menu in plain HTML `/apps`.
- Make the Dev AIDE Workspace file tree resizable when it sits beside the editor.
- Reserve space at either end of the work area. Allow free placement and optional snapping. Collapse and
  restore each area independently.
- Let the Commons/Comms drawer float as a group and let tabs detach and rejoin it in either position.
- Give each window its own working layout. Save named layouts on the server for the user, including the
  tools and optionally the main screen.
- Include the desktop client's bundled home window. Make its flexible layout, floating tools and saved
  layouts usable offline with the screens and data available on the device. Save named layouts offline,
  sync them automatically on reconnect and keep both versions when edits conflict.
- Replace QZ Tray with native desktop printing. Support PDF, PNG and ZPL II, separate printers for
  documents and labels, and automatic printing with a workstation default and a one-time choice for each
  purchase.

The decisions above set the scope. The controls, storage details and checks marked as proposals below
describe one way to deliver it.

## What the release showed

The browser review used the fresh release and a disposable framework demo at 1080 × 1920 CSS pixels.
The initial desktop and BOSS observations came from source review. See the
[follow-up checks](#resize-and-visual-follow-up) for the live results.

| Observation | Consequence |
| --- | --- |
| Header ended at 51 px. Dev AIDE Workspace and Comms Inbox ended at 1883 px. The footer ran from 1891 to 1920 px. | Reclaim all 37 px, including the 8 px gap. Both screens should end at 1920 px with no space reserved. |
| Files, Search, Tasks and Reloads occupied about 271 px of a 280 px pane. Actions wrapped below. | Measure the controls to set the minimum width. At 990 px the tree was already stacked. |
| Undock this tab opened a 400 × 560 Chat window. Dock returned Chat to the strip beside Call. | Keep the existing single-tab action and add a way to move the whole group. |

The [original window manager](../../docs/ui/Qvt-Client.md#floats) already moves, resizes, minimizes and
maximizes windows. It previews half and quarter snaps, docks tools at their home and supports keyboard
movement. Its saved rectangles alone cannot express “stay in the left half below the editor.”

## Shell and Workspace

**Footer and attribution.** Remove the visible footer from both application shells. In each header's
user menu, put the existing localized, versioned [Built on MR Moqui](https://www.moqui.org/) link after
Logout. Center the small text below a thin rule.

- In `/qapps`, append the link to the existing user menu.
- In the [plain HTML header](../../runtime/components/base/webroot/screen/includes/navbar.html.fancy), move
  Logout into a small user menu with the link below it. Keep History and the theme toggle where they are.
  The existing History menu's native HTML controls offer a pattern that also works without JavaScript.

Remove the associated footer theme entries and unused shell configuration. Keep the plain HTML
[end-of-page template](../../runtime/components/base/webroot/screen/includes/Footer.html.fancy) that loads
scripts, forms and dialogs.

**Site Map.** Remove the application links, the Tools shortcut, the `ScreenTree` route, nested screen,
related transition, styles and screen-specific security data. Keep the shared grants for AppList and Terminal
and leave public site maps alone. Replace the obsolete targets in `DeviceCredential` and `SecurityDevice`
with a live restricted screen. Check that access is denied for the intended reason. A missing route proves
nothing about device restrictions.

**Proposed sizing rule.** The shell supplies the actual bounds available to a full-height screen. Measure
from the screen's own top to the lower boundary of that space. Remove the extra bottom padding and local
pixel deductions for full-height screens. Preserve ordinary page padding, the mobile keyboard behavior and
the bounds of screens inside a float. Check Inbox, Chat, Workspace, Maps, Terminal, Assist and split panels.
Use the same bounds when a drawer, header or reserved area changes size.

**Workspace divider.** Reuse the left drawer's drag behavior in
[Dev AIDE](../../runtime/components/dev/dev-aide/screen/devstatic/DevAide.js). Measure the header and tabs with
their padding and borders under the active font, language and zoom. Let secondary actions wrap. Keep room
for the editor. When the panes stack, hide the divider and preserve the user's preferred width for later.
Proposed controls include arrow keys on a focused divider and a reset to the default width.

## Working on a portrait monitor

The two centered handles start just under the header and at the bottom edge. With both areas closed they
take no height. Pull either handle inward to leave space. It can stay empty, hold free windows or hold
snapped windows. This example shows one possible arrangement.

```text
┌──────────────────────────────────────┐
│ Header                               │
├──────────────────────────────────────┤
│ Monitoring                           │
├───────────────── ━━ ─────────────────┤
│ Dev AIDE Workspace                   │
│ File tree │ Editor                   │
│           │                          │
├───────────────── ━━ ─────────────────┤
│ Terminal          │ Assist           │
└───────────────────┴──────────────────┘
```

**Snap and resize.** Moving the bottom handle resizes both snapped tools. A free window joins the row
if its top edge is within 16 CSS pixels of the boundary when the drag starts. The top handle works
the same way with a window's bottom edge. Each window keeps its width and opposite edge. The handle
leaves other windows alone, even if it passes their edges during the drag.

The handle pauses at the smallest height that fits the row. Allow 200 pixels per window or the
tool's own minimum if larger, plus its outer margin. With a 200-pixel stop, dragging to 216 through
184 pixels holds the row at 200. At 183 it snaps shut and minimizes the row. Double-click the handle
to close or reopen the space at its last open height. Manually minimized windows stay minimized.
Empty space still adjusts freely.

**Align free windows.** Park two windows near the bottom. If the browser or desktop window grows
taller, each free window within 16 CSS pixels of the old bottom moves down by the same amount,
keeping its gap. Windows farther away stay put. Shrinking the viewport still keeps windows in reach.

Drag a left or right resize grip within 16 CSS pixels of the center line or either third to align it.
The upper grip can meet the top of the lower reserved area. The lower grip can meet the bottom of
the upper area. A corner grip can align both at once. Drag past the 16-pixel range to release the
edge. Minimum sizes still apply. These adjustments leave the opposite edge and neighboring windows
in place. Move the edge more than 16 pixels away to leave the window independent of the handle.
The existing title-bar drop targets and keyboard adjustments for individual windows are unchanged.

**Proposed controls and limits**

- Extend [WebrootFloats.js](../../runtime/components/base/webroot/screen/webroot/js/WebrootFloats.js).
  Preview full width around the center of an open area and a half around the middle of each side; elsewhere, out to the
  edge and the corners, the window stays free. Drag out to release a snap.
  Keep the existing half and quarter snaps at closed edges and the right-edge target for docking.
- Store the edge and position for a snapped window. Recalculate its rectangle as space changes. Preserve a
  usable main area, the handles, title bars and the minimized window strip. Terminal and Assist currently
  need at least 640 × 320 CSS pixels together before spacing. Offer only targets that fit.
- Double-click a handle or activate it from the keyboard to toggle between zero and its last height.
  Track which windows the collapse minimized so an already minimized tool stays minimized.
- Keep the existing handheld and under-600-pixel behavior. A temporary reduction in available space should
  leave the preferred arrangement recoverable.

### Commons/Comms and other windows

Add **Undock drawer** beside **Undock this tab**. Each tab belongs to one place at a time.

| Action | Drawer | Chat |
| --- | --- | --- |
| Detach Chat | Remains at the right edge | Floats separately |
| Undock the drawer | Floats with the remaining tabs | Stays where it is |
| Dock Chat | Stays in its window | Rejoins the floating group |
| Dock the drawer | Returns to the right edge | Stays in the drawer |

**Proposed behavior.** Move the existing tab contents so drafts, scroll positions and badge updates
survive. Header shortcuts raise the window containing the requested tab. Save the grouping in named layouts.
If the last tab leaves, hide the empty group and keep a way to return a tab.

**Recommendations.** Use the existing **Open in a window** action for monitoring screens and dashboards.
Chatter, Files, individual tray tabs, live calls, Assist and terminals already float. Two useful additions
would be screen documentation beside the work it explains and a list's detail preview pinned to one record
while comparing another. Mail Compose already has minimize and pop-out controls. The two additions remain
proposals.

## Independent windows and named layouts

Two windows on identical portrait monitors can have different arrangements. Navigation and reloads should
preserve each window's own state. Save named layouts under the user's account on the server so they can be
recalled in another browser or desktop application window. Applying one changes only the requesting window.

| Apply “Development” while reading Inbox | Main screen afterward | Tools restored |
| --- | --- | --- |
| Saved with **Include current screen** unchecked (default) | Inbox | Monitoring, Terminal and Assist |
| Saved in Workspace with the box checked | Dev AIDE Workspace | Monitoring, Terminal and Assist |

**Proposed design**

- Put Save, Apply, Rename and Delete in Arrange. Keep a way to open it with no floats visible. Only an
  explicit save updates a named layout. Fit the layout to the current display without changing saved sizes.
- The current shared browser storage entry lets the last window to save affect what another reloads.
  Keep the live arrangement in per-window session storage scoped to the account. A saved definition holds
  edge heights, collapse state, tool identities, drawer grouping, free rectangles, snap targets, window
  order and minimized state, with an optional main screen.
- Store one versioned definition per named layout on the server. Enforce ownership for each operation.
  List names and revisions. Fetch definitions on demand in the browser and cache them on the desktop for
  offline use. The [preference mechanism](../../docs/ui/Qvt-Client.md#preferences)
  sends updates in response headers, which makes it a poor fit for full workspace definitions.
- Reuse open tools and preserve drafts. Save only approved screen paths and navigation parameters. Recheck
  access on restore, skip actions, downloads and unavailable items, and explain omissions while opening the
  rest. Honor unsaved work before navigating. Keep credentials, drafts and live session IDs out of presets.
- A [terminal session](../../docs/ui/Terminal.md#sessions-that-outlive-the-page) can already be active in
  another window. Offer a picker when needed. Applying a layout must never take over another window's
  terminal, start a shell command or join a call.

### Desktop home and offline use

**Include the bundled home.** Give the desktop home window the same handles, snapping, collapse and
restore, floating tools and named layouts as the application windows. Keep the home arrangement independent
of any other window. A user who loses the connection can keep arranging tools and apply a cached layout.

The browser, desktop local node and remote application windows use the shared `/qapps` shell. The remote
client's [home window](../../crates/moqui-desktop/shell/screens/Root.qvue) has its own Chat panel, history
and navigation. It [bundles Inbox, Chat and calls](../../docs/ui/Desktop-Client.md#bundled-screens-and-app-windows)
and opens other screens in application windows.

**Proposed behavior.** Reuse the shared window manager in the home window. Let the home shell supply its
own tools and keep ownership of drafts, calls and notification handling. Preserve the separation between
bundled content and screens loaded from a server.

| Apply a layout with Inbox, Chat and a server dashboard | Result in the desktop home |
| --- | --- |
| Online | Restore Inbox and floating Chat. Offer to open the dashboard in an application window. |
| Offline | Restore available mail and Chat from the account's store. Mark the dashboard as needing a connection. Keep its saved position. |
| Reconnected | Sync saved layouts in the background. Let the user open the dashboard without disturbing changes made offline. |

Cache named layouts in the [account's store](../../docs/ui/Desktop-Client.md#the-store-and-offline-answers)
while connected. Follow the existing [device rules](../../docs/ui/Desktop-Client.md#device-modes-and-client-conf)
for account switching, shared sign-out and account removal. Keep unavailable tools in the saved definition
even when applying only part of a layout. Recheck access when opening server screens.

### Saving layouts offline

**Save locally and sync automatically.** A named layout saved offline is available immediately on that
device, including after restarting the desktop app. When the connection returns, sync the save under the
same account. If another device edited the same layout, keep both versions. Syncing a definition never
rearranges an open window.

| Example | What the user sees after reconnecting |
| --- | --- |
| Save a new “Packing” layout offline. | “Packing” appears once on the server and is available on the other device. |
| Change “Development” offline while the server copy stays unchanged. | The saved changes become the new version of “Development”. |
| Change “Development” on both devices before they reconnect. | The server version remains available alongside a clearly named copy of the offline edit. |

**Proposed sync design.** Add layout saves to the desktop [outbox](../../docs/ui/Desktop-Client.md#the-outbox-and-drafts).
Store the local change and queued save together. Include the layout ID, the server revision the user
started from and a unique request ID. Keep changes to the same layout in order. Reuse the request ID on
retry so a lost reply cannot create another layout or conflict copy.

Show pending, synced and failed saves in Arrange. When a conflict creates a copy, tell the user which
copy contains their changes. Keep unsent edits available for retry and include them in the existing
shared-device sign-out warning.

## Native desktop printing

**Printer selection.** Choose a Main printer for documents and a Label printer for shipping and return
labels. Remember the automatic destination for the account on this workstation. Show it beside Buy and
allow an override for that purchase only. The next purchase uses the saved default again.

| Example | Result |
| --- | --- |
| Default is the desktop Zebra printer | Send the new labels to that printer once. |
| Operator selects Warehouse Packing 2 for this purchase | Send only to that network queue. The Zebra remains the default. |
| Operator selects no automatic printing | Keep the purchased labels available to download or print later. |

Keep ordinary printing, downloads and the [server's network printing services](../../docs/dev/JS-Framework-Services.md#printservices-imageservices).
The desktop's web-tab Print command does not provide direct routing. The previous Marble QZ calls used PDF.
[Mantle's Shippo integration](../../runtime/components/addon/mr-mantle/service/mantle/ext/shipment/Shippo.js)
defaults to 4 × 6 inch PDF and offers other sizes, PNG and ZPL II.

### Proposed desktop contract

Extend the [desktop bridge](../../docs/ui/Qvt-Client.md#in-the-desktop-app) for local node and signed-in remote
application windows. Keep arbitrary web tabs isolated. The desktop host owns printer discovery, explicit
printer selection, format compatibility and permission for automatic jobs. A screen requests a role and
authorized documents for the active account. Keep local printer names and permissions off the layout server.

| Format | Handling |
| --- | --- |
| PDF | Preserve page order and media size. Default to color and fit for documents, monochrome and actual size for labels. |
| PNG | Use the intended physical size and resolution. Ask for missing dimensions before submission. |
| ZPL II | Send approved label data only to a queue explicitly configured for ZPL II. Bypass page scaling and color settings. |

Check the format and destination before submission. Offer a compatible printer or download if the chosen
printer is missing or incompatible. Never redirect silently. Preserve the existing order per printer and
default to one copy per file. Confirm platform support for queue discovery, rendering and raw ZPL submission
with actual printers before retiring the old path.

### Shipment purchase and reprinting

[Marble's Buy flow](../../runtime/components/addon/mr-marble/screen/SimpleScreens/Shipping/PackShipment/PackSummary/ShipmentRates.xml)
can request network printing and separately flag local printing. Its success count includes skipped work.
The proposed replacement uses one destination and an ordered list of newly issued labels.

1. Show the selected destination before Buy. Permit purchase without a printer.
2. Identify each issued item by purchase, package and direction. Include outgoing and return labels when
   both were bought. Exclude previously issued, missing and refunded labels from the automatic batch.
3. Dispatch to the chosen path once. Repeated responses and page reloads must not print again. Report a
   failure per file and continue independent items. Distinguish queue acceptance from physical completion.
4. Reprint selected files without buying again. If submission is uncertain, show that state and leave the
   retry to the operator.

### QZ removal

- Migrate the four direct print actions in [ShipmentDetail](../../runtime/components/addon/mr-marble/screen/SimpleScreens/Shipment/ShipmentDetail.xml)
  and the references in ShipmentPackages, PackPackages, PackSummary and ShipmentRates. Check the shared
  shipment templates and Mantle label services. Preserve the independent BOSS facility printing paths.
- Remove the QZ UI, loader, package and build references, preference defaults, signing route and QZ-specific
  host API. Update type declarations, fixtures, tests, deployment notes and security references. Preserve
  signing utilities used by other features. Treat existing operator key files separately from code cleanup.

## Implementation phases

Start with the visible shell fixes and a small native print trial. The layout work can ship independently
of printer availability. Keep QZ available to existing callers during migration. Switch each action to one
printing path before removing the old integration.

| Track | Order | First useful result |
| --- | --- | --- |
| Shell | L1, then L2 and L3 independently | Inbox and Workspace reach the bottom. Users can resize the tree and reserve space. |
| Windows | L3 → L4 → L5 | Terminal and Assist stay aligned. The whole tray can float. Each window keeps its arrangement. |
| Desktop | L6 can start after L4. L7 needs L5 and L6. | The home window can use the same controls, then save and sync layouts offline. |
| Printing | P1 → P2. P3 can start once P1 defines the job format. P4 needs P2 and P3. P5 follows P4. | Confirm printer compatibility early, then replace the shipping actions and remove QZ. |

The framework repository owns L1–L7 and the desktop bridge. The shipping changes span separate
`mr-mantle` and `mr-marble` repositories. Check BOSS compatibility without changing its facility printing
contract. Keep the framework and add-on changes linked by their phase IDs. Update the client guides and
any linked HEMP designs with the changes they describe.

### L1. Remove the footer and Site Map, then fix full-height sizing

1. In webroot, change `WebrootVue.qvt.js`, `QvtConfig.js`, `apps.xml`, the HTML navbar and both theme data
   sets together. Move the attribution before removing its source. Check existing installations as well
   as fresh loads so old theme rows cannot bring the footer back.
2. Remove the Site Map entries and screens described in [Shell and Workspace](#shell-and-workspace).
   Update the Tools home, security data, page helpers and route assertions in the same change.
3. Expose one measure of the available content area. Start with zero reserved space. Apply it to Workspace
   and Inbox first, then the other full-height consumers listed above. Rebuild affected bundled templates.

**Check.** Extend the webroot shell and layout regression specs for menu placement and the sizing rule.
Update `DeviceCredential` and `SecurityDevice` to prove the replacement target exists and the restricted
device is refused. Inspect both shells with the footer gone, including plain HTML without JavaScript.

### L2. Make the Workspace divider adjustable

After L1, change `Workspace.qvue` and `DevAide.js` in `dev-aide`. Share the drawer's pointer handling,
measure the minimum at layout time and clamp the preferred width when the editor needs space. Recalculate
after fonts load, zoom changes and pane resizes. Keep the stacked and guided views usable.

**Check.** Extend the `DevAide` client regression spec with width bounds, keyboard adjustments and the
stacked transition. Check that returning to a wide view restores the preferred width and the open editor.

### L3. Reserve space and make snaps follow it

After L1, add top and bottom heights to the shell's content calculation. Keep the float layer over the
full usable window so tools can cross either boundary. Give each window independent live state before
adding snap information. Read existing saved rectangles as initial free positions when compatible.

Implement the [handle and snap rules](#working-on-a-portrait-monitor). Remember each area's last nonzero
height and which tools it minimized. Coordinate changes with terminal fitting, maximization, home docking
and the window strip.

**Check.** Extend `WebrootFloats` and `WebrootVue.qvt.layout` for zero heights, both edges open, minimum
sizes, drag out, manual minimization, resize and reload. Check a free window away from the boundary
stays independent. A smaller viewport must leave a way to bring every tool back.

### L4. Float the Commons/Comms drawer as a group

After L3, register the group in the existing window manager. Route header actions and Dock to the owner
of each tab. Move the mounted content once, preserving its state and subscriptions. Handle the last tab
leaving or rejoining, closing the group, and a theme that supplies a different set of tabs.

**Check.** Extend `WebrootTray` and the float tests for the [drawer transitions](#commonscomms-and-other-windows).
Verify one live instance per tab, intact drafts and scroll, working badges and independent minimized state.

### L5. Save and restore named layouts across devices

After L4, add the account-owned record and services in the framework, plus webroot actions and Arrange
controls. Keep the layout format version separate from the revision used to detect concurrent edits.
Return a stable layout ID and revision on save. Support a request ID so the offline client can safely retry.

Build the restore path in order. Validate the definition, resolve available tools and screen access,
honor the optional main screen, then fit the windows to the actual bounds. Reuse open tools. Report
unavailable items individually. A server without the new services should still allow local rearrangement.

**Check.** Add a server regression spec for layout ownership, revisions, invalid targets and repeat saves.
Extend client coverage for both main-screen choices, two independent window snapshots, missing tools and
an occupied terminal. Confirm a save from a smaller display changes the preset only on explicit request.
For example, save on a portrait monitor, apply on a laptop and reopen on the original monitor.

### L6. Bring the window manager into the desktop home

After L4, integrate the shared controls and float layer into [Root.qvue](../../crates/moqui-desktop/shell/screens/Root.qvue).
Use the home's existing navigation, Chat panel and call ownership. Register bundled tools locally and
route server screens through application windows. Keep a single owner for shortcuts, Back, notifications
and active media. Update the bundled screen list and generated output where needed.

**Check.** Extend `ShellStart` and relevant desktop regressions for navigation, focus, account changes and
one active call. Confirm narrow views and the shared mobile templates retain their current behavior.

### L7. Cache named layouts and synchronize offline saves

Once L5 and L6 are in place, connect the desktop home to the layout services. Extend the `moqui-client`
account store and outbox, expose the capability through the desktop bridge and show pending saves in
Arrange. Implement the [offline rules](#saving-layouts-offline), including replay after restart and the
case where a second local edit follows a conflicted save. Keep subsequent edits with the user's copy.

**Check.** Add store and outbox regressions for a lost reply, repeated delivery, ordered edits, conflict
copies, sign-out and account removal. Extend `ShellSync` or `ShellRetry` for the visible state. Verify that
cache refresh cannot overwrite pending changes or alter the arrangement in another window.

### P1. Prove native printing on the supported desktop platforms

Start independently of L1. In `moqui-desktop`, define a small job description with an item ID, printer
role, format, media dimensions, copy count and an authorized document reference. Identify the local queue
and submission mechanism for Linux, macOS and Windows. Keep operating-system details behind the host.

**Check.** Use a fake queue for regression checks of format selection and result handling. For each
platform, record the queue, driver, stock, job ID and result of the [physical checks](#physical-printer-checks).
Use the findings to decide how each platform will render PDF and PNG and pass ZPL II to a compatible
queue. An unavailable printer leaves a hardware check open. Continue with the simulated queue in P2–P4.

### P2. Add printer setup and controlled submission

After P1, implement the [desktop contract](#proposed-desktop-contract) in the host and
[page bridge](../../crates/moqui-desktop/src/bridge.js). Add Main and Label selectors, automatic printing
permission, a test print and the remembered workstation destination. Expose supported roles and formats
to application screens. Keep local choices separate for each account on the workstation.

Have the host resolve the authorized reference for the active account. Restrict automatic jobs to the
configured role and supported content. Keep arbitrary paths, URLs and raw command strings out of the
page interface. Return a result per item with the queue job ID when available.

**Check.** Extend desktop bridge regressions for local node and remote app requests, denied web tabs,
wrong accounts, missing queues, unsupported formats and revoked permissions. Verify that a rejected job
never reaches the queue and no other printer receives it.

### P3. Identify the exact labels issued by a purchase

Use P1's item format in [Mantle shipment services](../../runtime/components/addon/mr-mantle/service/mantle/shipment/ShipmentServices.xml)
and [Marble shipment transitions](../../runtime/components/addon/mr-marble/template/shipment/ShipmentTransitions.xml). Return
stable references for the newly issued items in package order, including direction and format. Reuse
existing shipment access checks and retained label data. Keep the existing network service usable by its
other callers. Make a deliberate reprint distinguishable from a repeated purchase response.

**Check.** Cover issuance and skipped, refunded or missing items in Mantle's shipment regressions.
Check the carrier format mapping alongside `ShippoGateway` and label access alongside `LabelUrl`.
Use fixtures for these rules. No live carrier purchase is needed.

### P4. Switch Marble to one destination per purchase

After P2 and P3, migrate the [five shipping screens](#qz-removal) in `mr-marble`. Capture the destination
at Buy and keep it with that purchase. For a network destination the server submits the jobs. For a
desktop destination only the initiating client submits them. The no-print option submits neither.
Track the submission outcome per item so a refresh cannot repeat the batch. Keep deliberate reprints
separate. Preserve ordinary printing, downloads and the available network options in browsers and older
desktop clients.

**Check.** Add Marble regression coverage for the override, next purchase, returns, per-file failures and
uncertain submission. Verify the network service is called only when selected. Check the document links
and BOSS extensions still work. Record physical printer results before P5.

### P5. Retire QZ Tray and its supporting code

After all callers have migrated, search the framework and add-ons for remaining QZ use. Complete the
[removal list](#qz-removal) in the framework, including build manifests, the signing transition, Rust and
JavaScript bindings, generated declarations, configuration and operator references. Refresh the client
assets and document the native setup, existing key-file handling and browser alternatives.

**Check.** Verify a clean build contains no QZ client dependency, requests no QZ script or signature,
and offers no obsolete settings. Check existing accounts with legacy preferences and confirm that shared
signing utilities and independent server printing still work.

## Implementation results

| Changes | Local commits and guides |
| --- | --- |
| L1–L2. Both user menus, full-height pages, Site Map removal and Workspace divider | Framework `43f4c2b4c`, `1d3bc0936`, `73be0ef8e`, `35dab7d24`, mr-boss `f673b17a` and the [Workspace guide](../../docs/tools/Dev-AIDE.md) |
| L3–L6. Reserved space, detached tabs and drawer, per-window state, saved layouts and bundled home | Framework `49753d848`, `6a2766ab7` and [Named layouts](../../docs/ui/Qvt-Client.md#named-layouts) |
| L7. Account cache and ordered offline saves | Framework `a328c32b6` and [Saved layouts](../../docs/ui/Desktop-Client.md#saved-layouts) |
| P1–P2. Native jobs, queue selection and workstation permissions | Framework `6c1a7dc7b` and [Direct shipment printing](../../crates/moqui-desktop/README.md#direct-shipment-printing) |
| P3–P4. Issued label references, one destination per purchase, document printing and deliberate reprints | mr-mantle `409b14c9` and mr-marble `c984f465` |
| P5. Remove QZ Tray, its signing endpoint and client library | Framework `5ec99f9ee` and mr-l10n `527eb40`. [Deployment notes](../../docs/Run-Deploy.md) cover existing keys and preferences. |

**Focused checks.** The live portrait walks verified both account menus, the Inbox and Workspace bottom
edges at 1080 × 1920, fitting the divider to enlarged tabs, stacking at 990 pixels, and retaining the
same editor. Terminal and Assist snapped side by side, collapsed and restored. Chat kept its panel while
moving between the drawer, a group window and its own window. Opening a layout in another browser window
and resizing it left the first window unchanged.

The server regressions covered ownership, invalid targets, retries, stale deletes and chained edits to a
conflict copy. The desktop tests used a local account store and simulated transport. The browser sync walk
used real server writes and a stand-in for the desktop cache and queue. It checked that a restart, another
device's edit and a lost reply left exactly two versions without moving either window.

The shipment walk used fixture shipments and real label PDFs with simulated queues. It covered a no-print
override, the next purchase, uncertain submission, continuing to the next item and manual reprinting.
The native bridge and queue adapters were exercised without sending a physical job. The retired signing
route returned 404. Existing operator keys and old database preferences were left in place.

### Resize and visual follow-up

**Shared window manager** (`8a13a5d18`). The [alignment controls](#working-on-a-portrait-monitor)
update as the viewport changes. The session write waits until the resize settles, with a last save
when the page closes. The webroot regression checks covered the 16- and 17-pixel boundaries, odd widths,
minimums, both corners, keyboard adjustments, free movement, reloads and switching accounts.
All 156 focused features passed.

**BOSS Files** (mr-boss `24eae038`). Chromium on a disposable BOSS demo showed a second scrollbar
from an inactive child screen. Its placeholder now stays hidden until a child opens. The wide sidebar
also leaves the storage total clear of Arrange. The new overflow assertion failed before the fix.
Afterward the Files layout regression and 18 server features passed, and the screen lint reported
zero parse failures.

| Live Files check | Observed after the fix |
| --- | --- |
| 1080 × 1920, no reserved space | The list ended at 1920 with no extra page scroll. |
| Top 260, bottom 420, then bottom 260 | The list ended at 1500, then 1660. The page height matched its content. |
| 1440 × 900, then 390 × 844 | The main area retained 360 pixels in landscape. At phone width the handles disappeared and the list reached 844. |
| Return to portrait, collapse, open Drives and go back | Both handles returned and the original list filled the page again. |

**Desktop home** (`bc868ef58`). Built and ran the Linux desktop client in development mode on an
isolated display with its own profile and a disposable local demo. The native window loaded the
bundled home at 1280 × 860, then resized to 1080 × 1920. Mail occupied the area from 310 to 1500
below a 50-pixel header and a 260-pixel reservation. Chat snapped into the lower right at 540 × 420.
Saving with **Include current screen** showed **Synced**. After reloading and confirming the screen
change, applying the layout brought back Mail and the snapped Chat window.

- Resizing Chat by its left grip released the snap and aligned the edge to 720. Shortening the native
  window to 1540 and growing it to 1920 kept the free window flush with the bottom. Corner grips
  also aligned to 360 and 540 horizontally and to 310 and 1500 vertically.
- The setup card in a 304-pixel Mail column had squeezed its copy into 68 pixels. The button now
  wraps below the text, which had 210 pixels in the same view.
- The floating title bar now holds the Chat actions and unread badge. Docking restored the panel
  toolbar. When Mail was open, the floating panel used Mail's URL for Chat requests. The new test
  reproduced the incorrect **Mark all read** path. The panel now keeps the server's Chat path.
  The rebuilt bundle, 12 shell checks and the live route check passed.

**Corner square** (`d49da5758`). Removed the dev and test square and its color setting. Remove
any local `dev-marker-color` override on the webroot webapp when upgrading. The Tools page in a
desktop application window had a clear lower right corner. Chromium checked both body classes.
All 73 focused browser features, 4 configuration features and 8 type generation checks passed.

**Follow-up regressions**

| Check | Result |
| --- | --- |
| `MOQ_TEST_PARALLEL=0 ./moq test-framework` | All ten stages passed. The workspace had 10,781 passes and 166 ignored tests. The command-line checks had 912 passes and one skip. All 1,506 server and 13 demo features passed. |
| Framework browser stages | 882 offline and 203 live features passed. Security proofs had 73 passes and 11 skips. |
| `./moq test-apps --debug --nobuild` with the rebuilt server | All three stages passed on the default four workers. All 6,119 server features in 907 specs and 53 browser features passed. Security proofs had 31 passes and 3 skips. |
| `./moq test-clients mobile desktop` | All 593 tests passed across mobile, mobile with phone and desktop. |
| `cargo lint`, `cargo lint-min`, script and screen lint | Both Rust checks passed. No errors or warnings in 6,961 scripts and no parse failures in 2,608 screens. |

An earlier Assist cancellation test returned 409 when the message was already taken. It passed twice
alone and in the full rerun. Framework, basic-comms and webroot had timing warnings at 63.2, 14.4
and 79.3 seconds against budgets of 43, 13 and 78. No budgets changed.

The first application run overlapped a rebuild. Four BOSS server specs and one browser spec
exceeded 15 seconds, and four other browser specs could not start their fixture servers.
On three workers, the browser and proof stages passed. The server run found an existing task
where the SupportChannels fixture expected a project with the queue's ID. ProductsSuppliers
took 15.23 seconds. All affected checks passed twice in focused runs.

### Handle drag and double-click follow-up

In Chromium on the running development instance, two windows starting 0 and 16 pixels from the
lower boundary moved together. A third at 17 pixels kept its position. All three retained their
360-pixel widths. The lower handle held at 200 pixels through 184 and shut at 183. Double-clicking
restored the row, including after resizing it to 420 pixels. The upper handle also closed at 183,
reopened with a short drag and restored its 330-pixel height on double-click.

Session and named layouts remember the side and outer margin of a free window minimized by the
handle. Opening the area restores the original width even on a taller monitor. Restoring a window
from its chip makes it independent again.

All 159 focused browser checks and 5 layout service checks passed. Script and screen lint were
clean. The framework run passed 1,507 server, 13 demo, 885 offline browser and 203 live browser
features, plus 73 security proofs with 11 skips. Framework and basic-comms had timing warnings.
The run exited with one failure in the Rust workspace. An Assist HTTP test received the previous
scripted reply instead of an approval request. It passed twice alone and the complete host
integration target passed on rerun (318 passed, 56 ignored).

### Initial regression results

| Check | Result |
| --- | --- |
| `MOQ_TEST_PARALLEL=0 ./moq test-framework` | 10,781 workspace tests passed and 166 were ignored. The command-line scripts had 912 passes and one skip. All 1,506 server features and 13 demo features passed. |
| Browser stages of the same framework run | 879 offline and 203 live browser features passed. Security proofs had 73 passes and 11 skips. |
| `./moq test-apps --debug --nobuild` with the rebuilt server | 6,119 server features in 907 specs and 53 browser features passed. Security proofs had 31 passes and 3 skips. |
| `./moq test-clients` | All six runs passed, including Tauri with speech, mobile with phone and the desktop app. Across configurations, 1,095 tests passed and 3 were ignored. |
| `cargo lint`, `cargo lint-min` and `./moq verify-js` | Both Rust lints passed. Verified 857 files from 48 libraries. |
| `moqui lint --scripts` and `moqui lint --screens` | 6,961 script files with no errors or warnings. No parse failures in 2,608 screen files. |

The first framework run exposed an obsolete phone map test that still reserved space for the footer.
It failed twice in isolation. The corrected test uses the shared sizing helper and passed twice in
isolation. The framework component also exceeded the failure threshold during the overlapping run.
Running the stages in sequence kept the server tests below that threshold, with warnings for framework
(46.6 seconds against 43), basic-comms (15.2 against 13) and tools (16.1 against 13). The webroot
offline run also warned at 78.1 seconds against 78. Budgets are unchanged.
An earlier focused run timed out on the ShellSync voice and video check. It passed in isolation
and in the framework suite.

## Verification and handoff

**Phase completion.** The focused checks above belong in regression because they exercise a rule or a
specific failure. Run the specs of what the phase touched and check screen lint, with the
[checks for the files changed](../../docs/Build-Test.md#before-a-commit) in each repository. The suites and
budgets are [the full run](../../docs/Build-Test.md#the-full-run)'s, at the end: `./moq test-framework` for
framework changes, `./moq test-apps` for add-ons and
`./moq test-clients` for desktop and shared client changes. Review regenerated templates and declarations.
Run `./moq verify-js` after changing JavaScript build inputs.

**Acceptance coverage.** These are complete workflows, filed under each component's
`test/acceptance/client/`. Extend an existing walk where it already covers the scenario. Run only an
added or changed spec unless separately requested. Acceptance runs are independent of phase completion.

| Component and passing spec | Scenario |
| --- | --- |
| webroot · `PortraitLayout` | Check both user menus, no Site Map, the 1080 × 1920 bottom edge and normal page padding. Snap Terminal and Assist, collapse and restore, move the same Chat panel and check saved layout isolation in a second window. The tray regression checks draft continuity. |
| dev-aide · `WorkspaceLayout` | Resize the tree using pointer and keyboard, enlarge the tabs, stack and return with an editor open. |
| webroot · `DesktopLayoutSync` | Save offline, restart, edit on a second device and reconnect after a lost reply. Confirm one conflict copy and no unexpected window movement. |
| mr-marble · `ShipmentPrintRouting` | Use fixture labels and simulated queues to check a workstation override, the next purchase, a partial failure and selected reprints. |

The first sync walk could not start under basic-comms because its unrelated `PresenterWalkFixtures`
setup attempted a protected `ArtifactAuthz` change. The walk exercises the shared shell and layout
service, so it now lives in webroot, where it passed twice. The presenter fixture remains unchanged.

### Physical printer checks

**Pending on hardware.** The Linux test machine had no running print scheduler or installed queues.
Windows and macOS were unavailable. The QZ removal followed the simulated routing checks, before physical
qualification. Verify each intended workstation and driver before enabling automatic printing there.

Record these separately from automated tests. Print a multipage Letter document and a 4 × 6 inch label
to separate queues. Measure the label and scan its barcode. Repeat with a different stock size, a PNG
at known resolution and a ZPL II label on a compatible device. Verify that a mismatched queue receives
no raw data. Record missing hardware and any unverified platform combinations with the results.

## Open questions

No scope questions remain. The [printer checks](#physical-printer-checks) still need physical devices.
