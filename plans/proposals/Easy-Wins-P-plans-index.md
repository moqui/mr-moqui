# P. What the existing plans say is open: an index for matching code wins to plans

Read-only index, made Dec 15, 2026 from the checkouts under `/home/user/src` (mr-moqui 06ad9f0, mr-mantle b6b6cef,
mr-boss 18d6274, mr-marble 0e36c00, mr-pass 0ae3502, mr-home, mr-three). It records what the plans say and does not judge
whether an item is a win. Every row gives a file and line that was read. Scripts: `/home/user/scripts/P/`.

Path keys used in the "Where" columns (all repository-relative):

| Key | File |
| --- | --- |
| RW, FP, TN, DMR | `mr-moqui/plans/Remaining-Work.md`, `Future-Plans.md`, `Testing-Needed.md`, `Data-Model-Review.md` |
| plans/… , docs/… | `mr-moqui/plans/…`, `mr-moqui/docs/…` |
| impl-X, design-X, crosscut, usl, ss | `mr-boss/plan/impl-X.md`, `design-X.md`, `design-crosscut.md`, `usl-inventory.md`, `ss-inventory.md` |
| PSE | `mr-mantle/plan/payments-shipping-edi.md` |
| MU, MRN | `mr-marble/plan/MR-Upgrade.md`, `MIGRATION-REVIEW-NOTES.md` |
| pass/… | `mr-pass/plan/…` |
| home, three | `mr-home/plan/initial-design.md`, `mr-three/plan/design-technical.md` |

## 1. How the plans are organized

- **mr-moqui/plans.** A plan moves from `proposals/` (no code) to the root (active) to `archive/` (built); what a built
  plan left goes to three digests (plans/README.md:197-199, :8-10): **RW** (open for v0.1.0; tables `Area | Item |
  Source`), **FP** (after v0.1.0; bullets under an area heading, each naming its archived plan) and **TN** (checks not
  run). So grep RW and FP first; an archived plan's own "Later" section is the longer form of an FP bullet.
- **mr-moqui/docs.** A guide's open items are under a heading `Not yet`, `Not built`, `Not here`, `Known gaps` or
  `Limits` (18 headings; `grep -rn -i -E '^#+ .*(not yet|not built|not here|known gaps)' mr-moqui/docs`), and as
  paragraphs that start `**Not built**` or `**Not yet tested with …**`.
- **mr-boss/plan.** Each `impl-<app>.md` ends with `## 5. Open questions` (table `Question | Decides | Notes`),
  `## 6. Findings` (rows `F<n>` with what was done) and `## 7. Later` ("Designed, not in this build:" bullets;
  `impl-drawers-commons.md` uses `## 6. Later`). `design-<app>.md` screen tables have an `Impl` column: `xml (built P4)`
  against `xml (later, impl-<app> §7)`. `design-crosscut.md` §7.1 lists shared needs as `CX-*` rows ("A proposed name
  is not an implemented API"), §3.32 has a "Not yet" sentence for maps, §9 is its Open table.
- **mr-boss inventories.** `usl-inventory.md` (Mantle services) and `ss-inventory.md` (Marble forms) have `Designed in`
  and `Implemented in` columns; a cell that starts with `—` gives the reason nothing was built (section 4).
- **mr-mantle.** `plan/payments-shipping-edi.md` has a step table (:371-379) and an "implementation record" per built
  step, each with **Known limits** and **Deployment gate**. `Planning.txt` and `ServicePlanning.txt` are old lists;
  in the second an `X` marks a done service.
- **mr-marble.** `MR-Upgrade.md` §11 has `### Left` by area (:780-858); each batch note `impl-*.md` ends with `## Left`;
  `MIGRATION-REVIEW-NOTES.md` starts each item with *Open*, *Fixed* or *Resolved*.
- **mr-pass.** `implementation-forum.md` has `### S2 limits`, `### S3 limits`; `implementation-smithy.md` has a
  "Not built:" line after each DG step; `impl-shop.md` has `## 7. Later`; each design ends with `## Open`.
- **mr-home, mr-three.** Designs only, nothing built (mr-home/README.md:3, three:3). Stages H0-H5 (home:893-903) and
  T0-T7 (three:1176-1187); mr-three's asks of the framework are rows N1-N13 (three:1147-1161).
- **Stale wording to expect.** BOSS impl plans date from Oct 28 to Nov 15, 2026, and some "later" items were built after:
  impl-maintenance.md:6269 says the maps dialog is "not built" while crosscut:2282-2323 records it built Nov 25;
  RW:199 says "there is no built-in local model" while plans/README.md:122-126 records the Machine-Learning embedder;
  RW:275 still says "Next: Admin P8–P14"; impl-admin.md:5547 and RW:298 ask for agent screens that
  plans/README.md:192 lists as built (Assist2 AS4, AS7, AS8). Rows below keep the plan's words and mark these "stale?".

## 2. Open items by area

State words: **open** (RW, for 0.1.0), **after 0.1.0** (FP), **later** (an impl plan's §7, "designed, not in this
build"), **question** (impl §5), **finding** (impl §6), **limit** (a built step's known limit), **proposed** (no code),
**user's** (waits on the user). The heading is the row's area.

### Screens and shell

| Item (plan's terms) | State | Where | Pieces the plan says exist |
| --- | --- | --- | --- |
| Record panels from a screen's `context` line, so one declaration adds Chatter and RecordFiles | after 0.1.0 | FP:600-605 | mr-boss adds the panels to eleven Marble screens with one `screen-extend` each; `MarbleRecordPanels` checks them |
| Server-static `qjs`/`qvue` not remounted on a query-only navigation (F30); `type="none"` transition messages; `html-view`; `container-split` collapse and keys; `sri.getShellProviders` cache | open | RW:217-221 | |
| qvt static form-list "does not write row selection, saved finds, the column picker, first/second/last rows, aggregation, or the csv, text and pdf buttons yet" | limit | docs/ui/Qvt-Client.md:2018-2022 | the compatibility report names the screens that use them |
| qvt later: WebrootVue split, lists by width, file versions | after 0.1.0 | FP:561-578 | |
| High-level UI review's five changes (phone header location, landing page purpose, actions beside information, Dev AIDE editing space, System drawer groups) | open | plans/ui-review-high-level.md:5-13 | |
| UI review coverage still to run | open | RW:209-211 | |
| App start as fast as a native app, steps S0-S7 | proposed ("nothing here is built in the framework") | plans/App-Startup.md:1-4, :116-207 | a prototype |
| More app providers (palette, Today, quick-create, notification, dashboard) "using existing contracts" (CX-SHELL) | proposed need | crosscut:3392 | the XML Screen element is built |
| `view-timeline` element (Timeline stays a `.qvue`), `form-list` `group-by`, board WIP limits | later | impl-projects.md:764 | |
| Generic pivot and graph on any list, "Add to my dashboard" from any list | later | impl-insights.md:3360; impl-products.md:817 | "Add to my dashboard" exists for an analysis (impl-insights.md:2574) |
| Shared pieces repeated across apps (status chips C2-1, Drive file picker C2-5, location sender C2-6, tui twins C2-3) | proposed (review) | plans/proposals/Redundancy-Review.md:152-170 | each exists more than once |
| A shell layer provider (`shell-layer` on an app root) for mr-three (N2); navigation inside an embedded screen (N7) | proposed | three:1150, :1155 | theme rows as the interim (three:1170-1172) |
| Marble: an organization's labels "have no screen of their own" | left | MU:842-843 | |
| Assist drawer: "nothing opens its Constitution / Rules pane from a" link (F106) | finding | impl-admin.md:1752 | the pane exists; the drawer opens on `?assist=<conversationId>` only |

### Lists and forms

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| qvt's browser-side `require-when` on drop-down, text-area, radio and check, "which need a `required` prop" (F128) | later (framework) | impl-customer-service.md:3691; RW:271 | `require-when` works on the other field kinds |
| Camera scanning on `scan-input`; CSV mass moves | later | impl-warehouse.md:1374-1390; crosscut:4060-4096 | the `scan-input` form element is built (crosscut:3409) |
| Custom-field editor | later | impl-admin.md:5552; impl-projects.md:770 | |
| `moqui lint --screens`: an unknown attribute warns, an unknown element fails; decide | open | RW:246-247 | |
| Multi-element array with `field_op=in` fails in `searchFormMap` | open, framework | MRN:51 | a Set in an econdition works |
| Marble terminal list gaps (row links in box lists, `title=""` headers, `set` on a search drop-down in a row editor) | open, phase 4 | MRN:45-46, :59 | |
| Marble forms with no BOSS form: see section 4 (78 rows with a reason, 3 blank, 4 with neither cell) | inventory | ss, section 4 | |

### Search

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "Universal search result links go to the generic entity edit screens until the apps have record screens; the per-document hook predicate is not built" | open | RW:197 | the apps now have record screens and `get#RecordLink` (impl-products.md:815) |
| mr-mantle `search#Universal` can limit to the current party's rows (TODO) | open | RW:200 | |
| Semantic retrieval "has the development hash embedder and `LlmEmbedder` …; there is no built-in local model" | open (stale?) | RW:199 | plans/README.md:122-126 records the Machine-Learning embedder as built |
| Universal search hide rules (SEC-DAT-82) and other security decisions | open, user's decisions | RW:256-257 | |
| Knowledge suggestions on a case "ranked by a search index (F107)" | later | impl-customer-service.md:3702 | |
| Code search in Projects, read only | after 0.1.0 | FP:478; impl-projects.md:769; docs/Run-Deploy.md:3020; plans/Dogfood.md:1158-1179 | Dev AIDE has the widgets (next row) |
| Semantic catalog search for Shop "with the framework embedder" | question, later | pass/design-shop.md:1905 | Postgres search is the first release's |
| `get#InventoryProjectedInfo` "does not run"; `get#PriceHistoryInfo` "Left unimplemented … has no callers" | limit | plans/archive/SearchFacade.md:97, :506 | Insights registers the first as a metric source (usl:54-57) |
| Board text in search; spec results on a scenario | open (Dev HEMP §12) | plans/archive/Dev-HEMP.md:1060-1105 | |
| Extracted text of office files (docx, pptx, odt) for search and preview | deferred | RW:153; impl-drawers-commons.md:698-699 | PDFs, spreadsheets and text built Oct 21 |

### Files, content and revisions

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| WebDAV limits | open | RW:154 | |
| "A photo's date taken and position from EXIF … Nothing reads them today, for any format" | after 0.1.0 | FP:402 | |
| BankAccountDetail has no files ("not built"); invoice and payment content moved to shared record files | inventory reason | ss:785-786; usl:158, :229 | `Shared/RecordFiles` |
| One content model `RecordContent` for the eight legacy `*Content` entities (M1) | proposed, decided in part | DMR:364 | |
| Data proposal: three-way merge is in Dev AIDE; "the rest … is not built" | proposed | plans/proposals/Data.md:32-38 | |
| A file system or S3-like store behind content blobs (F11) | not built | docs/Run-Deploy.md:3020 | |
| Retention job for Commons | later | impl-drawers-commons.md:703 | Admin's Retention screen is also later (impl-admin.md:5517) |
| Smithy: a post's image shown inline; more than one file a post | not built | pass/implementation-smithy.md:535 | files are listed and downloaded |
| Git hosting limits (push of chosen refs, in-process SSH, submodules, LFS placement) | open | RW:166-179 | |

### Notifications, mail and messaging

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "BOSS's mail settings have no control for `EmailServer.storeAllowPlain`" (M5d) | open | RW:33 | the field and its check are built |
| "A held send goes at the job's next minute unless the client calls `send#DueDrafts` when its hold ends" | open | RW:35 | `send#DueDrafts` exists |
| mr-mantle `InboxThreads.spec.js` still makes a send fail; `ec.factory.getTool("MailCapture").enable()` would replace it | open | RW:36 | the MailCapture tool |
| A stored NotificationMessage keeps `showAlert`, "`get#UserNotifications` returns it on each row, but no client reads it" | open, a decision | RW:258 | server side stores and returns it |
| Comms' own mounts of MessageTemplates, SendingProfiles, Suppressions and CampaignDelivery, "with a Comms settings area and a readiness provider of its own" | later | impl-marketing.md:8408-8410; crosscut:705-708; RW:279 | the four screens are built in `Shared/` and mounted under Marketing only |
| Moving the store emails and the Forum's notices onto sending profiles and the delivery ledger | later | impl-marketing.md:8409-8410; pass/impl-shop.md:2171 | ledger and profiles built for Marketing (RW:301) |
| Mail intake rule actions: proposed `createApplication`, `createExpenseLine`, `createMaintenanceRequest`, `createLead`, `createQuoteRequest` | proposed need (CX-MAIL-INTAKE) | crosscut:3418 | `createRequest` and `createWorkItem` are built |
| Receipt confirmation email, exception notices from CountReview and Ship (F402); Warehouse mounts "send no shipment email" | later / not built | impl-warehouse.md:1388; usl:1766; ss:932-933 | Mantle's `send#ShipmentStoreEmail` |
| Period-close and tax notices ("close and tax send none today"); dunning letter print | later | impl-accounting.md:1489-1494 | |
| "The lifecycle completion and exception notice (design §16): not built" | later | impl-admin.md:5568 | the outcome is on the lifecycle record |
| mr-marble Notifications `allNotifications` hole (F209, F210); `apps/ScreenTree` broken | found, not changed | impl-admin.md:5555-5567 | |
| Mailbox email bridge, an IMAP or JMAP server, S/MIME and PGP, archive policy | later | impl-drawers-commons.md:702 | |
| Admin MailDomains, MailDomainDetail and `check#AddressClaim` for Comms | later | impl-admin.md:5516-5517 | |
| Back-in-stock notice for Shop | question | pass/design-shop.md:1903 | "Mantle has the availability service and the ledger will exist; it needs one small request record and a job" |
| `replyToAddresses` not kept on the stored EmailMessage | limit | pass/implementation-forum.md:62-63 | |
| Messaging proposal | proposed, 0 of 6 phases | FP:676-677 | |

### Calls, chat, SMS

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| Comms steps not built: C4 WhatsApp and others, C3b leftovers, C6a-c Matrix, C2, C5 | after 0.1.0 | FP:11-25 | |
| "Left out of the built steps": recording, captions, SIP items, voicemail forward and reply by email, call handling schedules, queue skills, chat bridges, encrypted chat, XMPP | after 0.1.0 | FP:27-59 | |
| Caller names from `call-context` for every kind of call and text; a Contacts screen beyond the sync | after 0.1.0 | FP:129-132 | `call-context` exists |
| A local user's photo on a chat push and a ring: "the framework keeps no user image (mr-boss does: `upload#MyPhoto`, the `userPhoto` transition)" | after 0.1.0, "Medium" | FP:157-161; docs/ui/Mobile-Client.md:1043-1045 | mr-boss's photo and transition |
| A link preview's picture through an image proxy | open | RW:103 | previews are text only today |
| Log call from the Call screen "has no caller's number or account preset (the call's parties are not read)" (F119) | finding | impl-sales.md:6341 | the call-actions slot and Log call exist |
| An Inbox `message-actions` slot (F121); a permission test on Chat's and Voicemail's ext-actions | later | impl-customer-service.md:3710; RW:271 | call-actions slot exists |
| ChannelAutomation (scripted chat, chatbot steps, telephony adapters) | later | impl-customer-service.md:3679; design-customer-service.md:130 | |
| SMS after the first release; WhatsApp with C4 | later | impl-marketing.md:8389-8397 | SMS stage built (RW:301) |
| SIP: calendar-based schedule from a provider (BOSS's calendar), text to speech for prompts, numeric extensions, phone provisioning | not yet | docs/interfaces/SIP.md:856-877 | schedules by hours and dates |
| Voicemail: a voicemail as an event in the `external` room; forward and reply by email | not yet | docs/interfaces/Voicemail.md:223-232 | download and Call back |
| SMS adapters "Not yet tested" with Twilio, Sinch, JMP; GroupMe, iMessage, RCS, SIM likewise | untested | docs/interfaces/SMS.md:383, :505, :560; GroupMe.md:3; iMessage.md:3; RCS.md:3; SIM.md:3 | adapters built |
| Video help from an order through Customer Service and an Event with a CallLink (L7) | later | impl-commerce.md:3560; pass/design-shop.md:1908 | the meeting model |
| Call summaries, a booking link (Sales design §19) | later | impl-sales.md:6617-6619 | |
| Calls for mr-three: join without ringing (N4), audio per publisher (N5), call state to members not in it (N6), audience role (N12) | proposed | three:1152-1154, :1160 | "small changes to calls that help Comms too" (three:1164) |
| Whiteboards left: a board drawn in place in Knowledge (`m-whiteboard`), a project's boards, planning boards, Maintenance's Markup of a photo | later | impl-drawers-commons.md:691-695; FP:183 | whiteboards built in the framework Nov 21-24; Knowledge opens Comms' editor |

### Maps and location

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| View map "Not yet": the Projects, People and Warehouse variants of InvoiceDetail, a purchase order's ship-to from its facility, Warehouse's receipt, return and transfer ShipmentDetail, Products' Supplier360 mount, the Insights record mounts | not yet | crosscut:2324-2328 | `Shared/LocalMap.xml` mounted under 12 apps, adapters in Mantle (crosscut:2282-2323) |
| "BOSS could later register its own `MapRoute` rows" | later | crosscut:2318-2319 | |
| Map layers for Commons calendar, Projects work, Maintenance dispatch; Insights geographic reports "Optional future drill" | rollout table | crosscut:2353-2361 | |
| CX-MAPS's settings entry in Admin "with the framework Maps configuration (F22)" | later | impl-admin.md:5550 | framework Maps configuration screen |
| "The account's Devices list shows each device's packages (`MapPackageDownload` records each download's device and revision; nothing shows it yet)" | open | RW:87 | the entity is written |
| "Monitor shows counts of live shares (… nothing in Monitor reads them yet)" | open | RW:88 | |
| Maintenance: "the maps dialog and the lists' map layers of crosscut §3.32 (CX-MAPS)" not built | later (stale? see section 1) | impl-maintenance.md:6269; RW:276 | |
| Sales: the account and contact maps of design §4 "with the framework's Maps work" | later | impl-sales.md:6613-6616 | |
| Maps later: WFS-T, more data, spatial queries, routing, PASS public maps (a published-data adapter), Check In | after 0.1.0 | FP:355-366 | |
| HOME over the built framework Maps (H1c) and its two acceptance walks | proposed | home:898, :964-987 | "Framework Maps P0–P3 are built" (home:908) |
| 3D for Maps | later | three:1187 | |

### Reports, datasets, alerts, dashboards

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| Insights metric sources are "registrations, not calls: no Insights screen calls them yet" (`get#SalesOrderSummary`, `get#SalesInvoiceSummary`, `get#InventoryProjectedInfo`, `get#InventoryAtDate`, `get#Utilization`, `get#OperationPerformanceReport`) | inventory note | usl:54-58 | the services and the `MetricRegistration` rows |
| Insights' catalog registration of Commerce's reports and its attention provider | later | impl-commerce.md:3555 | Commerce's reports |
| Insights registering Manufacturing's report providers (F143) | later | RW:269 | |
| Report engine asks: a registered domain drill service, field classes on a business dataset, and others | open | RW:300 | Dashboards screens mountable under an app root (built) |
| CashForecast and `mantle.ledger.CashForecastServices` (INS-12); the funnel after Marketing's visits; analysis notebooks; public links | later | impl-insights.md:3358-3362; design-insights.md:142 | |
| Usage analytics for stewards (Q3), "alerts to a Comms chat room (Q4)" | later | impl-insights.md:3395 | alerts and chat rooms both built |
| `run#ScheduledReport` "delivers any schedule by id to any caller; harmless while no screen calls it" | framework note | impl-insights.md:360-361 | |
| Shipped report definitions, one dashboard and alert-rule templates per app (CX-OPS-REPORTS) | proposed need | crosscut:3421 | mr-mantle ships `report/*.json` |
| "A range of a document as a styled panel" (`m-report-panel`), "About 3 to 5 days" | after 0.1.0 | FP:644-647 | table panels of a range exist |
| Terminal: "no dataset source when starting a document" | after 0.1.0 | FP:661 | |
| Marble: the framework's report screens are mounted, but "a business dataset is read only once an administrator admits it (Marble admits none)" | left | MU:845-846 | |
| Monitoring limits (flame graph, geomap zoom, git sync, scrape targets, log patterns); later: server-JS profiling, tenant isolation, public dashboard links | open / after 0.1.0 | RW:44-47; FP:282-292; docs/tools/Monitoring.md:1537-1541 | |
| Sales report permission for BOSS's Sales app (F338) | question | impl-accounting.md:1034 | |
| Projects saved reports | later | impl-projects.md:829 | |
| FinancialRatios Total Assets differs from the Balance Sheet | open, Mantle | MRN:16 | |

### Agents, Assist, MCP, A2A, AI tasks

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "The framework's agent screens (ADM-AGENTS): the AgentDefinition editor, A2A tasks and the gateway key shown once; AgentsHome links them when they exist" | later (stale? built per plans/README.md:192) | impl-admin.md:5547-5548; RW:298 | Assist2 AS4, AS7, AS8 |
| "`preview#Audience` is not exposed to Assist … an aggregate-only operation (bucket counts) would be the tool" (F389) | finding | impl-marketing.md:8308 | the service |
| AccessInspector and `explain#Access` "(with its Assist exposure)" | later | impl-admin.md:5515 | |
| Assist's `admin_find_users` "(not exposed to MCP)" | built note | impl-admin.md:5106 | the Assist tool |
| `AgentToolExposure` seed rows "only where no screen does the job"; each component ships its skills (CX-ASSIST) | proposed need | crosscut:3416 | |
| Image input for `AiTaskServices.run#Extract` (or OCR of an image) | open (framework ask) | RW:296; impl-people.md:9503-9505 | `run#Extract` reads PDF and text |
| Drafting procedure steps from a manual through `run#Extract` | later | impl-maintenance.md:6252 | `run#Extract` |
| Bill extraction (OCR) in Accounting's intake; QuoteExtraction | later | impl-purchasing.md:3677; impl-sales.md:6582-6587 | |
| AI opt-out built; "still: route to a local model" | open | RW:295 | |
| A2A: long remote tasks resumed by push, OIDC JWT, tenants, cleanup of old tasks | not yet | docs/ai/A2A.md:273-277 | |
| MCP: subscriptions, `completion/complete`, progress, legacy `initialize`, OAuth sign-in for `perUserAuth`, resources and prompts of remote servers | not yet | docs/ai/MCP.md:520-533; plans/archive/MCP-Resources-Prompts-Apps.md:134-138 | |
| Gateway: Chat Completions to a Responses or Messages model, files, batches, images | not built | docs/ai/Gateway.md:347-352 | |
| A2A, MCP, remote clients, gateway later items; presenter AP4-AP10 | after 0.1.0 | FP:502-522, :531-557 | |
| agent-code: P0 built, P1-P10 not; O11 "Move the Assist drawer from SSE to `/agentws`" after P1 | proposed | plans/agent-code/16-Phases.md:54; plans/README.md:50-53 | 49 of its 56 entities have no code (DMR:551) |
| Shopper agents over MCP: "The MCP and A2A servers refuse `EXTERNAL_USER` today" | question, later | pass/design-shop.md:1906 | |
| mr-three's Assist binding of specialist stations; HOME's Child Assist | later / proposed | three:1186; home:919-920 | |

### Machine learning and speech

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| Larger model, diarization, translated captions, training left "by strategy" | after 0.1.0 | FP:413-465 | |
| "Image models for mr-home's photo search and tags (CLIP-like) and OCR: a plan of their own on this engine" | after 0.1.0 | FP:444 | the engine |
| Captions and recording in calls | after 0.1.0 | FP:27-59 | |
| Text to speech covers voicemail greetings only; IVR prompts are uploaded recordings | not yet | docs/interfaces/Voicemail.md:225; docs/interfaces/SIP.md:864 | speech from text exists for greetings |
| An in-page audio recorder for voice notes | later | impl-maintenance.md:6269-6272 | |

### Sync (DAV, SFTP), EDI and integrations

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| Not built in CalDAV and CardDAV: sync-collection, scheduling, free-busy, iTIP REPLY, VJOURNAL | open | RW:160 | the `VCard` and `ICalendar` tools and both servers |
| Projected calendars and address books through owner services (CX-SYNC); CalDAV task exposure, `import#Calendar` booking check | proposed need / open | crosscut:3417, :4060-4096 | projections built for People, Marketing, Maintenance, Sales (usl:607, :1133, :1579, :2496-2497, "no screen") |
| Google and Microsoft 365 calendar subscriptions over OAuth; a CardDAV company directory | later | impl-drawers-commons.md:700; impl-people.md:9506-9509 | |
| `queueAckMessage` queues no acknowledgement: "the framework ships no `produce#AckSystemMessage` producer" | open | RW:70 | the button on SystemMessageDetail |
| E2, the SPS Commerce connection and one partner profile | not built | PSE:274-353, :377, :1262-1263 | E1 X12 services built Nov 2 (PSE:1129) |
| E1 limits: one set per interchange, element rules in `X12.js` not data, no automatic 855 rejection, SSCC and GS1-128 labels need the "Retail ASN and labeling" plan | limit | PSE:1244-1261, :396-397 | |
| Future EDI providers (Orderful, TrueCommerce, Cleo, Stedi), AS2, EDIFACT, 846/940/945 | later | PSE:355-367 | |
| EDI over SPS for Commerce; Purchasing: "no EDI or system messages" | later | impl-commerce.md:3561; ss:668 | |
| Webhooks, WebhookDetail and EventSubscription over DataDocument real-time feeds | later | impl-admin.md:5515-5516 | DataDocument feeds |
| "run records for Commons' contact import and Projects' work-item import, so Imports lists their runs (F13)" | later | impl-admin.md:5549-5550 | both imports and Admin's Imports screen exist |
| LDAP and SCIM provisioning; connection and protocol checks as Monitor synthetic checks | later | impl-admin.md:5552-5554; RW:299 | |
| ExternalStockSync (Warehouse) | later | design-warehouse.md:232; impl-warehouse.md:1367-1372 | |
| Bank file consumers with no screen caller in the inventory: `consume#Bai2SystemMessage`, `import#BaiVersion2` | inventory (neither) | usl:86-87 | |

### Payments and gateways

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| Authorize.Net (P1), PayTrace (P2): "No operator screen; the existing gateway actions (lookup, capture, refund) and System Message screens cover it"; PayTrace enhanced data "no operator screen beyond the gateway response lists, and the retry job is paused by default" | limit | PSE:704, :901-902 | both adapters built Nov 2 |
| A reviewed "resolve as not done / done" action for an unknown gateway outcome | limit | PSE:549 | lookups resolve it today |
| Stripe (P3) under its own plan; Shop names it "the second adapter" | not built | PSE:133-149, :378; pass/impl-shop.md:2173 | |
| App adoption: "Extend the existing internal payment actions and hosted invoice-payment hooks when connecting BOSS/Marble/PASS"; TUI lookup, capture, refund and a hosted-payment link | step 6 | PSE:151-161, :379 | |
| AcceptUI or another embedded provider form as an operator capability | later | pass/impl-shop.md:2172 | Accept Hosted was chosen for Shop's first build (PSE:664 calls it "not built" in Mantle's P1 record) |
| PayPal, NMI, Square, Adyen, GoCardless, Braintree | later candidates | PSE:163-175 | |
| Chargebacks: `mantle.account.PaymentServices.record#Chargeback`; Accounting's chargeback intake calling `reconcile#RefundedItem` | later | impl-accounting.md:1495-1497; pass/impl-shop.md:2170 | |
| One payment-attempt coordinator (CX-PAYMENT-ATTEMPT) | proposed need | crosscut:3427 | |
| Gift cards and store credit, click and collect | later (user's call Nov 5) | impl-commerce.md:3550 | |
| Financial account transfer and reversal in BOSS | later | usl:97-98; impl-accounting.md:1501-1502 | Mantle's `transfer#FinancialAccount`; Marble ported `create#InternalTransfer` (MU:872-873) |
| Multiple payment processors per store | old TODO | mr-mantle/Planning.txt:11 | |
| Services with no BOSS screen in the inventory: PositivePayServices 8 of 9, PaymentServices 20 of 84 | inventory | section 4 | Marble keeps NACHA and Positive Pay files (MU:150) |

### Accounting

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "`invite#Contact` is built and the demo uses it; no BOSS screen calls it yet (Customer360's and Supplier360's finance details are candidates)" | question, P18 follow-up | impl-accounting.md:1037 | the service |
| `get#StatementPrintInfo` "checks none, so no Accounting screen calls it" (F432); dated statement prints by month | question / later | impl-accounting.md:1041, :1500-1501; usl:89 | the service, less an access check |
| Banking: "creating a bank fee or payment from a bank line through a reviewed dialog (`create#TransPayment`)"; "BankAccountDetail's bank files box"; "`preview#CsvStatement` on the screen"; reopening a finished statement | later | impl-accounting.md:1498-1504; usl:183-184, :244 | the Mantle services; P8 shows NACHA and Positive Pay on PaymentRunDetail |
| Later screens: AdvancedPeriodRun, Leases, RevenueRecognition, Intercompany, ElectronicInvoices | later | design-accounting.md:316-319, :345 | |
| ProductionCostClose with Manufacturing | later (stale? design says built) | impl-accounting.md:1458-1463 | `mantle.ledger.ProductionCostServices` |
| Purchasing's callers of `check#Budget`, `reserve#`, `convert#` and `release#Commitment`; Marble's budget screens write Budget through entity-auto | later | impl-accounting.md:1473-1479 | the budget control services |
| Returns from P17: a return list and links from OrderDetail and Customer360; Warehouse's Reopen package path to `release#ShipmentDraftInvoice` | later | impl-accounting.md:1483-1488; usl:1218 | |
| Valuation: "the on-hand and package summaries of StockTransactions (AssetOnHand, ShipmentPackageSummary)" | later | impl-accounting.md:1513-1518; ss:349-353 | Marble's AssetOnHandSummary |
| Period close checks (WIP tie-out, uninvoiced receipts); collections items | later | impl-accounting.md:1505-1512 | |
| Not built with a reason: account header edit, invoice item details by asset or facility, bank detail edit, supplier credit entry, `repost#Invoice` | inventory reason | usl:91, :143-144, :177, :772; ss:249, :280-283, :295, :787 | Mantle services exist for each |
| Budget item details by asset or facility (F316) | later | usl:1258-1259 | `store#BudgetItemDetail` |
| Old service list entries without an `X`: `post#WorkEffortCost`, `autoApplyTo#Invoice`, `autoApply#Payment`, financial account reconciliation | old list | mr-mantle/ServicePlanning.txt:28, :51, :61, :103 | |
| Data model: M5 "all of it: `mantle.approval`", M4 part 2, Step 6 retention | left for the next work | DMR:95-123 | |

### Purchasing

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "`create#PurchaseRequestOrder`, which BOSS never calls but CrmMiscServices does (F4)" | built note | impl-purchasing.md:229; usl:1217 | RequestSourcing calls `convert#PurchaseSourcing` |
| "No caller in mr-mantle, mr-boss, mr-marble or mr-pass places a Purchase hold" | built note | impl-purchasing.md:449 | the Purchase hold type |
| From P17: a receiving checklist, a purchase inspection report and bill and match prints "under Purchasing"; supplier price and reorder import (F190) | later | impl-purchasing.md:3693-3698 | |
| LeaseOverview, MergeDraftPurchaseOrders; recurring agreement releases (F134) | later | design-purchasing.md:193; impl-purchasing.md:3671-3676; ss:655 | |
| Purchasing's mount of supply planning and conversion of buy suggestions (CX-PLANNING); placing and approving the service PO; supplier portal's subcontract view | later | impl-manufacturing.md:3024-3031 | Manufacturing's planning run |
| Supplier360 lists bills and payments, "not purchase orders" in Accounting | inventory reason | ss:748 | |
| Partner alert (R-XC-45), supplier qualifications (R-XC-46) | open (crosscut §9) | crosscut:4060-4096 | |

### Sales and commerce

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "a target's audit history (quota, basis, the reason) is kept in the audit log but no screen shows it" (F282) | finding | impl-sales.md:6504 | the audit log rows |
| Later rows: ContractSchedules, Commissions, Territories, AssignmentRules, LeadIntakeForms, QuoteExtraction, QuoteConfiguration, ManufacturingEstimate, Rentals | later | impl-sales.md:6582-6587 | |
| Marketing's PASS `SubmitForm` page for lead intake "not built"; "Sales' side, store#LeadIntake, built P5" | later | design-sales.md:332; impl-marketing.md:8413 | `store#LeadIntake` |
| "a carrier rate lookup without a store (Warehouse)"; a project from an order line; Commons' record tags for deal tags | later | impl-sales.md:6613-6616; impl-projects.md:822-827 | `get#ShipmentRates` (crosscut §9) |
| "`find#StoreDeliveries` is scoped and read only (no screen uses it yet)" | built note | impl-commerce.md:1957 | the service |
| "Other apps' registrations and mounts: Admin §14 readiness (`check#StoreReadiness`) and recovery (`retry#StoreMessages`), Admin §11's ChannelImport import target" | later | impl-commerce.md:3553-3554 | both Commerce services |
| Shop later: social sign-in, back-in-stock, quote from cart, wishlists, recently viewed, a themed PASS Account, a PASS terminal UI | later / question | pass/impl-shop.md:2164-2174; pass/design-shop.md:1902-1909 | framework OIDC `sso`; Sales' quote flow |
| Marble: Sales' recurrence list and subscriptions, quote templates, requests for quote not ported | left | MU:802-809 | BOSS has them |
| Services no screen calls: SubscriptionServices 8 of 8, TenantSubscriptionServices 4 of 4, PromotionServices 4 of 7 | inventory | section 4 | |
| Order model ideas (config to sub-items, split OrderAdjustment) | old "maybe" | mr-mantle/Planning.txt:5-6 | |

### Warehouse and shipping

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "a product's storage type has no screen yet" (F215); "Which app edits a product's storage type" | finding / question | impl-warehouse.md:1218, :999 | `Product.storageTypeEnumId`, the `StorageType` enumeration, `get#Capacity` |
| "automatic package suggestions (PackOptions' `create#ShipmentAutoPackages` writes contents without issuing, F299)" | later | impl-warehouse.md:1382; usl:1753 | Mantle's service; Marble keeps automatic packages (MU:153-154) |
| Later rows: TraceabilityGraph, SupplyPlanning, DeliveryTrips, Capacity, ExternalStockSync, automatic waves | later | design-warehouse.md:176-232; impl-warehouse.md:1367-1372 | |
| Packages, carriers and labels for a transfer; `find#ShippingLabels`; ZPL | question / later | impl-warehouse.md:1007-1008, :1385 | P13's label path "takes any outgoing shipment with packages" |
| Customer Service's "Issue return label" over `request#ReturnLabel` | later (other apps' callers) | impl-warehouse.md:1400-1404 | the service |
| No BOSS group has REST authz (F36); `skip_locked` not exposed to scripts (F175) | finding | impl-warehouse.md:1059, :1198 | |
| Shippo (S1) limits: no customs, manifests, pickups, batches or multi-piece; a validated address is not rewritten; pending-label job paused by default | limit | PSE:1053-1071 | adapter built Nov 2 |
| Direct carriers (UPS, USPS, FedEx, DHL) "only when needed" | later | PSE:207-224 | |
| Not built with a reason: shipment header edit, parties, payments lists, line add, `reset#ShipmentPackage`, return item change | inventory reason | ss:906, :922-948; usl:1236-1238, :1741 | Marble keeps these edits (MU:153-154) |
| Positions and sizes for facility locations and placed assets (N8) | proposed (Mantle's) | three:1156 | |

### Products and manufacturing

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "AssemblyViewer and WallDisplay (the `BOSS_MANUFACTURING_DISPLAY` group is seeded in P1, with nothing to open)" | later | impl-manufacturing.md:3011; design-manufacturing.md:117-118 | the group |
| Later rows: Nonconformances, Gauges, DemandForecasts, MasterSchedule, FiniteSchedule, CustomerMaterialJobs, Batches | later | impl-manufacturing.md:3012-3015; design-manufacturing.md:138-156 | |
| "Manufacturing's ShopFloor as a device route group, with its shared-station operator switch" | later | impl-admin.md:5550-5551; RW:294 | shared-device credential built (Admin P18) |
| Products later rows: Configurations, ChangeNotices; `ProductGeo`, `merge#Product`, Commerce merchandising | later | design-products.md:179-182; impl-products.md:788-818 | |
| "Connections links into each type's list once Sales, Purchasing, Accounting and Warehouse have them (records link through `get#RecordLink` today)" | later | impl-products.md:815 | the four apps are built |
| A GS1 company-prefix provider; a global matrix widget | later | impl-products.md:817 | |
| ProductServices: 14 services designed for a Products screen with a blank Implemented cell | inventory | usl:1513-1537 | Products uses native replacements; "a Designed in entry alone is not an implementation claim" (usl:2043) |
| A 3D model as product content (N9) | proposed | three:1157 | |
| Products and Projects server-static marking waits on specs | open | RW:280-281 | |
| BOM conversion from `ProductAssoc`; legacy runs keep direct notes | DMR / left | DMR:538; MU:817-819 | |

### Maintenance

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "meter readings from equipment telemetry into `record#MaintenanceMeter`; monitoring alerts that raise a maintenance request" | later | impl-maintenance.md:6252-6254 | the meter service; Monitor alerts |
| "`store#ProcessDependency` has no screen caller" | built note | impl-maintenance.md:5488 | `store#ProcessStep`'s `dependsOnIds` is the path used |
| Later rows: Calibration (over Manufacturing's GaugeCalibration), ReliabilityReport, FleetContracts, TechnicianKiosk, OfflineExecution | later | impl-maintenance.md:6247-6251 | |
| Badge scan and PIN on other kiosks (Maintenance TechnicianKiosk, Manufacturing ShopFloor, Marketing CheckIn) | open (framework ask) | RW:294 | the shared-device credential |
| Facility certifications listed read only, "no writer is built" | inventory reason | usl:456 | `update#FacilityCertification` |
| Maintenance adopting AssetMaintenance; the maps of CX-MAPS | later | RW:269, :276 | |
| Markup of an asset's photo or a work order's image | later | impl-drawers-commons.md:694-695 | `m-whiteboard` |

### People and payroll

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "Projects' StaffAllocation adopting `check#Qualifications`" ("no People screen calls it") | later | impl-people.md:9496; usl:671 | the service |
| "no screen calls `reserve#ClaimSettlement`, so every claim is settled through accounts payable" | built note | impl-people.md:7805 | the payroll route in Mantle |
| "Read receipt from a photo … `run#Extract` takes text only" | later, waits on RW:296 | impl-people.md:9503-9505 | |
| Later rows: TalentPool, TravelRequests, PayrollStatements; localization | later | impl-people.md:9446-9452; design-people.md:206, :233, :237 | |
| Projects' cost reports on the costing rate; a leave marker in MyTime | later | impl-people.md:9493-9495; impl-projects.md:810-820 | |
| PASS careers page, graphic org chart, CardDAV company directory, mileage | later | impl-people.md:9506-9509; impl-drawers-commons.md:701 | |
| "The legacy pay calculation: 14 entities, no screen, the product's only real tax tables … Kept whole" | DMR | DMR:540; usl:25 | PayrollServices 24 of 24 and PayrollDocumentServices 6 of 6 have neither cell |
| What waits on People in Admin: `request#Provisioning`, `request#AccessEnd` | later | impl-admin.md:5521 | |

### Projects and time

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "Projects adopting the widgets: IronStone Projects' Code taking `m-file-tree`, `m-code-editor` and `m-diff-view`" | after 0.1.0 | FP:477-479; impl-projects.md:789-794 | Dev AIDE's three widgets |
| "Log time on a case through Projects' time services (R-CS-22)" | later | impl-customer-service.md:3679 | the time services |
| Time import presets; link to `mantle.other.budget`; Projects Home pieces | later | impl-projects.md:766-767, :785-787 | |
| Time: Start timer on the last item from Home, MyTime's global pins, a skills settings page, sprint capacity from availability | later | impl-projects.md:810-820 | |
| Billing: agreements, opportunities, purchase lines and MaterialEstimates on Money; a project from an order line | later | impl-projects.md:822-827 | |
| Designed with a blank Implemented cell: ProjectServices 6, TimeServices 7 (`upload#`/`import#TimeDetailFile`, `get#TeamTimesheetInfo`) | inventory | usl:1816-1821, :1851-1866 | Mantle services |
| Worker invoices from time; clock in for another person | inventory (blank / §7) | ss:187, :192, :780-781 | Marble has both (MU:155-156) |
| Git services: "no BOSS screen calls them yet" (said Oct 21); 8 of 28 still have neither cell | inventory | usl:12; section 4 | |
| Dev HEMP: editing stories on a board "waits for the process editing plan (H26)" | open | plans/archive/Dev-HEMP.md:1105 | |
| mr-marble time screens; `create#Task` and `add#WorkEffortParty` checked by either rule | open | crosscut:4060-4096; MU:912-915 | |

### Customer service

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| External knowledge sources (product documents, the forum, an external knowledge API); who is viewing | later | impl-customer-service.md:3682-3687 | |
| A next-response clock; CX-AVAILABILITY | later | impl-customer-service.md:3697-3702 | |
| The BOSS moderation mount over the Mantle queue (§13.4) "is not built" | limit | pass/implementation-forum.md:60-61 | Comms/Moderation shows forum state (S3) |
| Privacy providers of Customer Service (F211), Commerce and Shop, Forum, Commons and Comms | later | impl-admin.md:5517-5519 | |
| Customer360 has "no create here" | inventory reason | ss:568-570 | Commons and Sales create parties |

### Marketing

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "Marketing's consent rules in TopicDetail's audience, which no phase of impl-marketing builds" | still waiting | impl-admin.md:5543-5544 | |
| Tracking: "The new code writes `TrackingCodeVisit` and `TrackingCodeOrder`; nothing reads them" | DMR, they stay | DMR:542 | the rows |
| Owners not built for Shop: "Marketing's tracking and visitor key, attribution at placement and the checkout opt-in" | later | pass/impl-shop.md:2168-2170; crosscut:3425 | impl-commerce.md:3556-3558 says Marketing picked up parts in P7, P15, P20 |
| The privacy provider; audit projections (F84); Insights' campaign to revenue funnel | later | impl-marketing.md:8400-8411 | |
| Later capabilities incl. WhatsApp; what Marketing builds over Sales | later | impl-marketing.md:8392-8397; impl-sales.md:6588-6603 | |
| Marketing CheckIn as a kiosk | open (framework ask) | RW:294 | |

### Forum, Smithy and public apps

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| Forum S2 and S3 limits: organization or group recipients, organization (verified-domain) grants, the Publishing app, Discourse edit history | limit | pass/implementation-forum.md:55-66, :102-113 | |
| Smithy not built: deployment filters, Deploy form's choice of a tag, `pulls/{n}/update`, merge request labels, members-only components by a token | not built | pass/implementation-smithy.md:508, :520, :545; pass/design-smithy.md:2801-2804 | the operation takes `refName` already (:545) |
| Dogfood DG9 (group server, rehearsals, cutover) H and C | user's | plans/README.md:86; plans/Dogfood.md:782 | |
| Dogfood later: Kubernetes drivers, Moqui as identity provider, passkeys, Publishing app, merge queue, registries, federation | later | plans/Dogfood.md:1158-1179 | |
| Public pages moved to mr-pass; PASS public maps; PASS careers page | later | impl-drawers-commons.md:704-708; FP:362; impl-people.md:9506 | |
| PASS pages framed by the village (N10) | proposed | three:1158 | |
| Pipelines: tag deployments, a static runner, Windows runners, log tailing across a cluster | not built | docs/interfaces/Pipelines.md:889-902; FP:490-494 | |

### Admin and settings

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| "the backup archive download, under the `ADMIN_BACKUP_DOWNLOAD` P1 seals" ("seeded and sealed now … though no screen uses it") | later | impl-admin.md:5519-5520, :349 | the permission |
| Later rows: Retention and holds, PrivacyRequests and PrivacyLookup, MailDomains, Webhooks | later | impl-admin.md:5515-5520 | |
| Workflow automation, DMARC and TLS items (design §17.4, §19) | later | impl-admin.md:5552-5554 | |
| `org.moqui.admin` families still open: protocol checks as Monitor checks, a job lag signal | open | RW:299 | |
| Admin's settings managers "hold no `PARTY_LOCATION_EDIT`" | not yet | crosscut:2327-2328 | |
| `store#PartySetting` checks the value only (Insights stores analytics settings through it) | left | MU:831-834 | |
| Stored secrets later: data directory apart from code, two-person deploy, special rotations, `rotate-root` across members | after 0.1.0 | FP:294-328 | |
| Vaults and managed instances | after 0.1.0 | FP:336-346 | |
| Web protection "Later": static lane, admin worker reserve, cluster-shared bans, 404 runs; load shedding default `off` | open | plans/proposals/Web-Protection.md:187-193; plans/proposals/Load-Shedding.md:69-79 | both implemented |
| Release-Checks RC1-RC3 "nothing built"; web tabs wait on it | plan | plans/README.md:132; RW:131 | |
| Cluster and edge "Not built" notes | not built | docs/Run-Deploy.md:2253, :2340, :2711, :2797, :2920 | |

### Desktop, mobile and TUI clients

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| Android: downloads and attachments not saved by the host; counts and presence (`setCounts`, `setPresence`) "do nothing"; event stream answered 503 | open | RW:138-139; docs/ui/Mobile-Client.md:1038-1056 | |
| Desktop: offline reply quotes with English labels (the server "would publish them"); Send later needs a connection | known gap | docs/ui/Desktop-Client.md:873-893; RW:140 | `QvtConfig.js` or `get#ComposeData` |
| iOS MD7; Autofill leftovers (bookmarks, "Save to Files") | after 0.1.0 | FP:222-260 | |
| TUI: a user's own key for one action, vi and emacs schemes, a two-way rich-text editor, a `diagram` component | open | RW:227; docs/ui/TUI.md:855-858 | |
| TUI later: no peek pane; `view-tree` row actions | after 0.1.0 | FP:582-588; MU:848-850 | |
| Browser terminal items; Dev AIDE hosted roots in the TUI | open | RW:238-240, :189-191 | |
| Wasm: "No login flow: calls run with authorization disabled, except renders" | open | RW:309 | |
| Marble terminal: status and resolution editables, file upload fields | open, phase 4 / limit | MRN:26, :42 | |

### Data model

| Item | State | Where | Pieces |
| --- | --- | --- | --- |
| Status Dec 14: Steps 4-6 implemented in part; left: gateway response import, M4 part 2, "M5, all of it", Step 6 retention, `verifyCode` in the audit log | left for the next work | DMR:44-123 | |
| M1 RecordContent, M2 notes as communication events, M3 `mantle.record`, M6 OperationReceipt, M7 MessageDelivery, M8 NamedLock and BucketCounter | proposed / decided | DMR:364-506 | |
| M10 legacy beside new (table), M11 entities ahead of their code | proposed | DMR:530-551 | |
| Framework support items F1-F11 and §11 faults (S1 open with a proposed fix, B14 and B15 proposed, the rest "Fixed Dec 12") | decided / open | DMR:666-678, :927-981 | |
| Redundancy review fix-first 1-10; Gotcha review fix-first 1-13 | proposed (reviews) | plans/proposals/Redundancy-Review.md:40-82; plans/proposals/Gotcha-Review.md:40-99 | |
| Old Mantle model TODO: multiple processors per store, shipment method cleanup, Accommodation entities, TemporalExpression to cron | old list | mr-mantle/Planning.txt:4-16 | |
| Request comment edit and delete on nested replies; `store#WikiPageCategoryMember` stores an extra field | open, Mantle | MRN:13, :27, :29 | |
| Wiki members and restricted pages: "`WikiServices` has move, restore and search but no service for a space's members or a page's restriction" | after 0.1.0 | FP:594-599; MU:846-848 | BOSS keeps the rules in `ironstone.commons.KnowledgeServices` |

## 3. Decided against or deliberately left out

| Item | Why (plan's words) | Where |
| --- | --- | --- |
| A BOSS control for `allowPrivateNetwork` | "Admin offers no control for it, by design"; the instance administrator sets it in Tools | impl-admin.md:2470 |
| Posted-ledger tools (un-post, re-post, move an entry) in BOSS | "which BOSS grants nobody"; Marble keeps them behind `ACCOUNTING_POSTED_EDIT` | MU:148-150, :707-709 |
| `repost#Invoice` in BOSS | "not built; a posted invoice is corrected by a credit memo" | usl:772 |
| Applying an invoice to a shipment | "a bill match links receipts, not shipment item sources" | usl:148-150 |
| Legacy payroll services and statutory documents in People | "People neither calls nor reads (design-people §8.4)" | usl:25 |
| Promotions, payments and manual reservation on a Sales order | "promotions are store-only"; "payments are Accounting's"; "reservation is Warehouse's" | ss:658-660, :675-678, :684 |
| Several parts on one order in BOSS | "one purchase part per order"; "one selling part per" order | ss:654 |
| Shipment payments, parties and header edit on Warehouse mounts | "the Warehouse mounts show no payments", "edit no shipment parties" | ss:922-929 |
| Marble's EditMessage purposes, QuickSearch, QuickLookup forms | Designed in is `—` (not carried forward) | ss:217-218, :1146-1148 |
| BOSS domains with no Marble screen (leads, cases, MRP, payroll, files, mail, chat and more) | "Out of scope, for a later effort"; if wanted later, "a find and a record screen in Marble's own style, not a mount of the BOSS screen" | MU:123-140 |
| Marble's dependence on BOSS for conversation and files | mr-boss extends eleven Marble screens when both are installed; "Marble keeps its notes and attachments and does not depend on BOSS" | MU:716-721 |
| Provider server SDKs; subscriptions, marketplace payouts, dispute automation, tax services, freight in the first payments scope | "no provider server SDKs"; "outside the initial scope" | PSE:19-26 |
| Obsolete OFBiz carrier wire formats; a second EDI provider or AS2 "merely to hedge" | "Do not port"; "do not reopen the initial one-provider scope just to add options" | PSE:221, :285-286, :400-401 |
| Raw card entry in the TUI | "it must not introduce raw card entry to imitate an embedded browser form" | PSE:160-161 |
| ML training of models | left to specialists "by strategy" | FP:445-462 |
| Signal adapter | waits for community interest | FP:87-172 |
| MuPDF and libclamav in Media | not pursued | plans/archive/Media.md:416-423 |
| Parts of T3 Code not ported to agent-code | table "T3 piece / Why" | plans/agent-code/16-Phases.md:60-68 |
| Forking BOSS apps or pass-through renaming services for HOME; home automation | "Do not fork whole BOSS applications"; automation is "later research" | home:87-89; mr-home/README.md:31-32 |
| DOM on 3D surfaces; Maps inside mr-three | "No DOM in 3D perspective"; "Maps stays in the framework" | three:1205, :1228 |
| Smithy clone under a mount other than `/` | "left until a site asks for it" | pass/design-smithy.md:2805-2807 |
| Shop later scope (Liquid compatibility, POS, loyalty, theme marketplace) | "Later, each with its own design"; "None blocks S1–S4" | pass/design-shop.md:1909 |

## 4. The inventories

**`mr-boss/plan/usl-inventory.md`** (3,067 lines). One row per Mantle `<service>` under `service/mantle/`, less test
services, SECAs and the REST definition (usl:5-7). Columns: `Service XML` (the service file) | `Service` (verb#Noun) |
`Designed in` (BOSS screen paths whose form summaries call it; blank when no design calls it) | `Implemented in` (built
screens that call it, "directly or through the `ironstone.*` services … but not into Mantle's own calls", usl:9; a cell
that starts with `—` says the design's call was replaced, not built, or left for §7). Later sections add services
gained during each app's build. Limits of what it covers: `EdiServices`, the gateway files (`AuthorizeNetServices`,
PayTrace, Shippo) have no row at all (`grep -c` gives 0), since they were added Nov 2 after the base list;
`CalendarDavServices` and `ContactDavServices` appear only as projection notes ("no screen", usl:2496-2497).

Method, rerunnable: `python3 -I /home/user/scripts/P/inventory_counts.py /home/user/src/mr-boss/plan/usl-inventory.md`
(add `--top 45`, `--by section`, or `--list dash|designed|neither` for the rows with line numbers). It reads every
table whose header has both columns and puts each row in one state.

| State | Rows | Meaning |
| --- | --- | --- |
| both | 1,328 | designed and a built screen named |
| dash | 117 | designed, and Implemented in starts with `—`: replaced by a native service (most), or "not built", "§7", "no writer" (24 rows) |
| designed | 51 | designed, Implemented in blank |
| impl-only | 477 | built screen named, no design path |
| neither | 313 | both blank: no BOSS design and no BOSS screen names it |
| not-carried | 41 | Designed in is itself `—` |
| total | 2,327 | 2,292 distinct file and service pairs (34 repeat in a later section); 210 distinct first-column values |

Files with the most designed-but-not-implemented services (dash + designed): InvoiceServices 17 (16 + 1),
ProductServices 14 (0 + 14), OrderServices 12, AssetServices 11, ShipmentServices 11, PaymentServices 8,
PaymentMethodServices 7, ReturnServices 7, TimeServices 7, ManufacturingServices 6, ProjectServices 6, PartyServices 5,
FinancialAccountServices 4, ShipmentInfoServices 4, ledger/AssetBookServices 4. Read with care: most dash rows name
the native service that replaced the legacy one, and the Products and Projects blanks are legacy services whose work
BOSS does natively ("Legacy service rows above stay blank where no BOSS screen calls that legacy API", usl:2043). The 24
rows that say not built or §7 are the real list: usl:91, :97-98, :143-144, :148-150, :177, :183-184, :244, :456, :772,
:1236-1238, :1258-1259, :1741, :1753, :1766, and the three "no screen" rows :534, :544, :671.

Files with the most services that have neither cell: PayrollServices 24 of 24, OrderServices 21 of 54, PaymentServices
20 of 84, ContactServices 19 of 29, TimeServices 18 of 33, AssetServices 17 of 46, FinancialAccountServices 15 of 25,
PartyServices 14 of 34, InvoiceServices 13 of 78, LedgerServices 10 of 33, CarrierServices 10 of 24, SubscriptionServices
8 of 8, PositivePayServices 8 of 9, GitServices 8 of 28, PaymentAutoPostServices 7 of 9, InvoiceAutoPostServices 7 of 9,
PayrollDocumentServices 6 of 6, TenantSubscriptionServices 4 of 4, GooglePartyServices 3 of 3, BaiServices 2 of 3,
OfxServices 2 of 3. BudgetServices: 11 both, 3 dash, 3 neither. product/CostServices: 10 impl-only. Many "neither" rows
are internal helpers or SECA targets, so a blank is a lead, not a finding.

**`mr-boss/plan/ss-inventory.md`** (1,168 lines). One row per `<form-single>` and `<form-list>` of mr-marble's screens
(ss:5-6): `Screen XML | Form | Designed in | Implemented in`, where a `—` in Designed in means "deliberately not
carried forward, with the reason in that design's Decided table" (ss:7). Same script:
`python3 -I /home/user/scripts/P/inventory_counts.py /home/user/src/mr-boss/plan/ss-inventory.md --by section`.

| State | Rows | Notes |
| --- | --- | --- |
| both | 752 | a BOSS screen carries the form |
| dash | 78 | designed, then not built or done another way, with the reason in the cell |
| designed, blank | 3 | WorkerInvoice forms: ss:187, :192, :781 |
| neither | 4 | EditParty ConvertToPersonForm and ConvertToOrganizationForm (ss:697-698); FindParty CreatePersonCustForm, CreateAccountForm (ss:752, :755) |
| not-carried | 5 | EditMessage purposes (ss:217-218), QuickSearch and QuickLookup (ss:1146-1148) |
| total | 842 | 25 sections |

Where the 78 dash rows are: Party 21 (EditParty 15: roles, identifications, relationships, "other apps' contexts on
Customer360, §7", ss:701-724), Order 18 (OrderDetail 14, ss:654-690), Accounting 13 (invoice item details ss:280-283,
shipments ss:287-288, supplier credit ss:295, on-hand summaries ss:349-353), Shipment 13 (ss:922-952), handheld 3
(ss:1129-1131, "not at handheld density"), Customer 3 (ss:568-570), Shipping 2, Survey 2, and one each in Asset
(EditContainer, ss:463), Return (ss:906) and Vendor (ss:1091). Twelve sections have every form carried: Catalog 80,
Facility 18, Gateway 6, HumanRes 2, Manufacturing 23, ProductStore 34, Project 26, Request 22, SimpleReport 9,
Supplier 4, Task 32, Wiki 18.

**Design screen rows marked later.** `python3 -I /home/user/scripts/P/design_impl.py /home/user/src/mr-boss/plan`
lists 36 screen rows whose `Impl` cell says later, waits or not built: Accounting 5, crosscut 4 (the Comms mounts),
Customer Service 1, Insights 1, Manufacturing 10, People 3, Products 4, Purchasing 1, Sales 1, Warehouse 6. They are the
"later" rows cited in section 2.

## 5. Keywords

| Area | Names a grep for a win would hit |
| --- | --- |
| Screens and shell | `screen-extend`, `widgets-extend`, `context` line, `MarbleRecordPanels`, `m-subscreens-active`, `html-view`, `container-split`, `sri.getShellProviders`, `shell-layer`, CX-SHELL, F30, F106, C2-1, C2-5, C2-6, S0-S7 |
| Lists and forms | `require-when`, `scan-input`, `group-by`, `view-timeline`, `row-open-field`, `focus-field`, `searchFormMap`, F128, F24 |
| Search | `search#Universal`, `get#RecordLink`, `LlmEmbedder`, `get#InventoryProjectedInfo`, `get#PriceHistoryInfo`, SEC-DAT-82, F107, F12 |
| Files and content | `Shared/RecordFiles`, `RecordContent`, `save#*ContentFile`, `update#InvoiceContent`, EXIF, docx, pptx, odt, M1, F11 |
| Notifications and mail | `EmailServer.storeAllowPlain`, `send#DueDrafts`, `MailCapture`, `showAlert`, `get#UserNotifications`, `MessageTemplates`, `SendingProfiles`, `Suppressions`, `CampaignDelivery`, `MessageDelivery`, `EmailRuleAction`, `createRequest`, `createWorkItem`, `send#ShipmentStoreEmail`, `allNotifications`, M5d, F121, F402, CX-MAIL-INTAKE, CX-DELIVERY |
| Calls, chat, SMS | `call-context`, `upload#MyPhoto`, `userPhoto`, `senderUserId`, `message-actions`, call-actions, `m-whiteboard`, ChannelAutomation, `sms-twilio`, `sms-sinch`, `sms-jmp`, C2, C4, C5, C6, F119, N4, N5, N6, N12 |
| Maps | `Shared/LocalMap.xml`, `MapRoute`, `MapAdapter`, `get#RecordMapContext`, `store#RecordLocation`, `MapPackageDownload`, `PARTY_LOCATION_EDIT`, `MAPS_USERS`, CX-MAPS, F22, H1c |
| Reports | `MetricRegistration`, `get#SalesOrderSummary`, `get#Utilization`, `get#OperationPerformanceReport`, `run#ScheduledReport`, `m-report-panel`, `CashForecastServices`, `store#Analysis`, INS-04, INS-12, F143, CX-OPS-REPORTS |
| Agents and AI | `AgentDefinition`, `AgentToolExposure`, AgentsHome, ADM-AGENTS, `explain#Access`, `preview#Audience`, `admin_find_users`, `AiTaskServices.run#Extract`, `/agentws`, AS4, AS7, AS8, AP4-AP10, O11, F389, CX-ASSIST |
| ML and speech | `LlmEmbedder`, captions, diarization, OCR, text to speech |
| Sync, EDI, integrations | `CalendarDavServices`, `ContactDavServices`, `CalendarProjection`, `get#TaskObjectTags`, `import#Calendar`, `produce#AckSystemMessage`, `queueAckMessage`, `EdiServices`, `X12.js`, `EdiX12`, SPS, `consume#Bai2SystemMessage`, EventSubscription, E1, E2, F13, CX-SYNC |
| Payments | `AuthorizeNetServices`, PayTrace, `StripeServices`, `PositivePayServices`, `NachaServices`, `record#Chargeback`, `reconcile#RefundedItem`, `transfer#FinancialAccount`, `create#InternalTransfer`, `PortalPaymentAttempt`, `poll#PaymentGatewayDetails`, P1, P2, P3 |
| Accounting | `invite#Contact`, `get#StatementPrintInfo`, `create#TransPayment`, `preview#CsvStatement`, `check#Budget`, `release#Commitment`, `release#ShipmentDraftInvoice`, `store#BudgetItemDetail`, `update#FinancialAccount`, `ProductionCostServices`, `mantle.approval`, F432, F316, AC-20 |
| Purchasing | `create#PurchaseRequestOrder`, `convert#PurchaseSourcing`, Purchase hold, LeaseOverview, MergeDraftPurchaseOrders, F4, F134, F190, CX-PLANNING, CX-SOURCING |
| Sales and commerce | `find#StoreDeliveries`, `check#StoreReadiness`, `retry#StoreMessages`, ChannelImport, `store#LeadIntake`, LeadIntakeForms, `SubmitForm`, `SalesForecast`, `get#ShipmentRates`, `SubscriptionServices`, F282, F42 |
| Warehouse and shipping | `Product.storageTypeEnumId`, `StorageType`, `get#Capacity`, `create#ShipmentAutoPackages`, `request#ReturnLabel`, `find#ShippingLabels`, `reset#ShipmentPackage`, `ShippoServices`, TraceabilityGraph, DeliveryTrips, F215, F299, F36, F175, S1, S2, N8 |
| Products and manufacturing | `BOSS_MANUFACTURING_DISPLAY`, AssemblyViewer, WallDisplay, `DeviceRouteGroup`, ShopFloor, `merge#Product`, `ProductGeo`, `clone#Product`, `create#VariantProduct`, Configurations, ChangeNotices, CX-QUALITY, N9 |
| Maintenance | `record#MaintenanceMeter`, `store#ProcessDependency`, `update#FacilityCertification`, GaugeCalibration, TechnicianKiosk, MT-16 |
| People and payroll | `check#Qualifications`, StaffAllocation, `reserve#ClaimSettlement`, `PayrollServices`, `PayrollDocumentServices`, `request#Provisioning`, TalentPool, TravelRequests, PayrollStatements |
| Projects and time | `m-file-tree`, `m-code-editor`, `m-diff-view`, `upload#TimeDetailFile`, `get#TeamTimesheetInfo`, WorkerInvoice, ClockInForm, `GitServices`, R-CS-22, H26 |
| Customer service | ChannelAutomation, `message-actions`, F107, F121, F211, CX-AVAILABILITY |
| Marketing | `TrackingCodeVisit`, `TrackingCodeOrder`, TopicDetail, CheckIn, F84, F389, CX-ATTRIBUTION |
| Forum, Smithy, PASS | `SmithyPipelines.js`, `requestDeploy`, `refName`, `addons.xml`, DG9, DG10-DG14, N10, S2, S3 |
| Admin | `ADMIN_BACKUP_DOWNLOAD`, AccessInspector, MailDomains, `check#AddressClaim`, PrivacyRequests, `store#PartySetting`, `allowPrivateNetwork`, RC1-RC3, F209, F210 |
| Clients | `setCounts`, `setPresence`, `get#ComposeData`, `QvtConfig.js`, `view-tree`, MD7, MT1 |
| Data model | `RecordContent`, `mantle.record`, `mantle.approval`, `OperationReceipt`, `NamedLock`, `BucketCounter`, `WikiSpaceUser`, `WikiPageUser`, `KnowledgeServices`, K1-K6, M1-M11, F1-F11, S1, B14, B15 |

## 6. Not read

- **mr-moqui/plans.** Testing-Needed.md beyond its headings and one grep (no join items found that way). Future-Plans.md
  was read except the detail of some bullets cited only by range. Data-Model-Review.md :125-359, :560-657, :736-926.
  Dogfood.md §1-§14 and §16 (only §15 and the DG9 heading). Dev-HEMP.md :32-1059. App-Startup.md beyond its head and step
  headings. agent-code files other than README.md and 16-Phases.md. proposals/Messaging.md and Bevy-Game.md.
  Redundancy-Review.md and Gotcha-Review.md beyond their fix-first lists and themes 3 and 4. The eleven ui-review-*.md
  files other than the high-level one (grep only; their findings are defects, and no "exists but not reachable" finding
  surfaced). Release-Checks.md, Debian-Packaging.md.
- **mr-moqui/plans/archive.** Only headings and a few sections; the "later" lists were taken from their FP digests. Not
  read: Comms-Framework "Left for later" (:1391), Comms-Messaging §19, LLM-A2A-Assist2 §1, IronCalc-DB, Autofill-Tools
  §7-§8, Assist-Presenter §6-§7, Tools-Fancy §10, Tools-Database §12, Terminal-Fancy2 §7, Comms-Whiteboard §9,
  design-dev-aide §20, Location-Sharing, Maps-Offline, Autodoc, Integration-Review, High-Level-Review, Machine-Learning
  and Media beyond their §7.
- **mr-moqui/docs.** Only the sections under the 18 headings named in section 1 for A2A, Gateway, MCP, Pipelines, SIP,
  Voicemail, Database, Monitoring, Qvt-Client, TUI, Desktop-Client and Mobile-Client; the "Limits" sections of
  Git-Hosting, XMPP, GroupMe, SIM, iMessage and Revision-Management, and Run-Deploy's "Not built" paragraphs, by their
  first line only.
- **mr-boss/plan.** Each impl plan's §6 Findings table (only rows that a grep for "no screen", "never calls", "not
  exposed" and like phrases returned), and all phase text. design-<app>.md bodies (only the `Impl` column by script).
  design-crosscut.md outside §3.32, §7.1 and §9 (so §7.3-7.11 need specs). ui-review-<app>.md (counts only: products 31
  and projects 36 open rows, drawers-commons about 46 "observed"; none read). review-core-apps.md, design-doc-guide.md.
  The body rows of the two inventories beyond the lists printed by the script.
- **mr-mantle.** payments-shipping-edi.md Phase 0 record and the detail of each step's record (:407-583 and the "Review
  fixes" lists); only scope, later candidates, the step table and Known limits were read.
- **mr-marble/plan.** MIGRATION-INVENTORY.md (27,935 lines), MIGRATION-STATUS.md's screen checklist, every `impl-*.md`
  batch note's own `## Left` (MR-Upgrade §11's digest was read instead), the nine `ui-review-*.md` files, MR-Upgrade §5-§8.
- **mr-pass/plan.** The three design bodies (only their Open sections), impl-shop.md §3 and §6, ui-review-shop.md,
  implementation-smithy.md DG1-DG8 beyond their "Not built:" first lines.
- **mr-home.** initial-design.md §3.1-§6 (read: §2, the app table, §7, §8). **mr-three.** Only design-technical.md §20-§23;
  concept.md and the design-world files were not read.
