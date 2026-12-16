# Part B: agents and the AI surface

Read only, from the clones of Dec 15 (mr-moqui 06ad9f0, mr-mantle b6b6cef, mr-boss 18d6274, mr-marble 0e36c00,
mr-pass 0ae3502). Paths are repo-relative. Script: `/home/user/scripts/B/skill_check.py`
(`python3 -I /home/user/scripts/B/skill_check.py /home/user/src`).

## 1. Summary

- Built: 5 visible tools, 28 service exposures, 34 skills, AI tasks, triggers, MCP tools, prompts, resources and
  Apps, A2A, semantic find, call transcripts. The apps use about half of it.
- Nine BOSS apps carry Assist content. Seven carry none: Accounting, Purchasing, Warehouse, Manufacturing,
  Projects, Products, Comms (500 screens in the first six). The agent reaches them only by `screen`, `data`, `search`.
- Their procedures are already written as help (80 files, 177 `ScreenDocument` rows) that no agent path reads.
  Cutting the twelve most used into skills is the biggest easy win.
- AI tasks have one caller in all four apps (the expense receipt). Three fits have every piece: the bill's header,
  a case's type on mail intake, product copy. Two Mantle skills point `run_tool` at services that are not tools.
- Semantic find, chat commands, triggers, evals and the MCP chart panel have no app user at all.
- 16 wins: 3 of value H. 6 are planned or partly planned, 1 goes against a plan rule, 9 are unplanned.

## 2. Wins

Effort: S = a day or less, a handful of files; M = up to about a week.

| ID | Win | Built (evidence) | Missing where (evidence) | The work | Effort | Value | Plan |
|---|---|---|---|---|---|---|---|
| B-1 | Procedure skills for month close, bank reconciliation, post a payment, enter and approve a bill, receive a PO, put away, pick, pack and ship, open a work order, approve a timesheet | Skill form with `screens:` and `risk:` in use: mr-boss/skill/sales-issue-quote.md:1-9. The procedures are written as help: mr-boss/docs/screen/accounting/Period-Close.md:1-8 (54 lines), Bank-Reconciliation.md (60), warehouse/Receiving.md (75). Screens exist: mr-boss/screen/Accounting/PeriodClose/PeriodCloseDetail.xml, Warehouse/Receiving/Receive.xml, Projects/Time/TimesheetDetail.xml | mr-boss/skill/ holds 24 skills, none for these six apps (listing in section 4). Marble has the legacy equivalents (mr-marble/skill/apply-payment.md, receive-purchase-goods.md) on /apps/marble paths only | One `skill/*.md` per procedure cut from the help doc, with `screens:`, aliases in skill/aliases.json and a line in test/skill-retrieval.json | S each (M for all twelve) | H | Partly planned: mr-boss/plan/design-crosscut.md:526-528 asks every component for skills; the per-app table :511-523 has "—" for Projects, Warehouse, Manufacturing and no row for Accounting, Purchasing, Products |
| B-2 | Assist chips and a "Log as note" action in the seven apps with none | `assist-prompt` and `response-action` shell providers in use: mr-boss/screen/Sales.xml:156-171, Maintenance.xml:145-149, Commerce.xml:61-74. How chips are gathered: mr-moqui/docs/ai/Assist.md:563-598 | No `assist-prompt` in screen/Accounting.xml, Purchasing.xml, Warehouse.xml, Manufacturing.xml, Projects.xml, Products.xml, Comms.xml (counts in section 4) | 3 to 5 `assist-prompt` rows per app root on the detail screens (invoice, bill, PO, receipt, work order, project, product); a skill of B-1 gives its own chip | S per app | H | Partly planned: same rule, design-crosscut.md:526-528; nothing in design-accounting, -purchasing, -warehouse, -manufacturing, -products or their impl files (grepped for `assist`, `assist-prompt`, `skill/`, `AgentToolExposure`) |
| B-3 | Read the bill: fill number, date, amount and currency from the uploaded bill | The whole pattern runs for receipts: mr-mantle/service/mantle/humanres/Expense.js:508-540 (`run#Extract` with `fieldMap`), text from ExpenseReceipts.js:61 (`ec.resource.extractText`), button at mr-boss/screen/People/Expenses/ExpenseClaimDetail.xml:66-68 | mr-mantle/service/mantle/account/InvoiceServices.xml:4684-4712 `import#Bill` takes referenceNumber, invoiceDate, currencyUomId, amount, contentFile, all typed by hand at mr-boss/screen/Accounting/Payables/Bills.xml:40 and Purchasing/Bills/BillList.xml:45 | A `read#Bill` service copying `readReceipt`, one transition and a "Read bill" button on the two import forms; the person reviews before saving | M | H | Planned, put off: design-crosscut.md:614-619 (L9); mr-boss/plan/impl-purchasing.md:3677 "designed, not in this build" |
| B-4 | Two Mantle skills send the agent to `run_tool` for services that are not tools | `run_tool` runs only `AgentToolExposure` rows (mr-moqui/runtime/components/base/framework/entity/AgentEntities.xml:116-139); pattern for a write exposure with approval: mr-boss/data/BossSetupSalesData.xml:328-353 | mr-mantle/skill/approve-placed-order.md:12-13 ("run the service only when no screen fits"), :20 ("or `run_tool` with `orderId`") and contact-info.md:13; no exposure exists for approve#Order, release#OrderHold, store#PartyContactInfo or get#PartyContactInfo (script output: 0 of the Mantle skills' services exposed) | Either four assistant-only rows in Mantle seed data with an artifact group, or strike the `run_tool` sentences | S | M | Unplanned: mr-moqui/plans/archive/LLM-A2A-Assist2.md:77 records the skills as built and names no exposure; grepped it, Future-Plans.md and Remaining-Work.md for the skill names and `run_tool` |
| B-5 | A first read tool for Accounting, Purchasing, Warehouse, Projects and Manufacturing | Cost shown by Sales: one `artifactGroups` block and one row per tool, BossSetupSalesData.xml:328-353, :400-421. Read services ready, typed and self-guarding: service/ironstone/accounting/HomeServices.xml:16, purchasing/OrderServices.xml:21, warehouse/InventoryServices.xml:35, projects/WorkItemServices.xml:26, manufacturing/HomeServices.xml:20 | No exposure in any of the five apps (section 4); an MCP client gets no typed tool for "what is overdue" or "what is on hand" | One artifact group and 1 to 3 `AgclRead` rows per app | S per app | M | Against a plan rule: design-crosscut.md:528-529 "exists only where no screen does the job"; design-commerce.md:193-194 repeats it. Section 3 gives the honest gain |
| B-6 | "Use as reply" and "Log as note" on a Customer Service answer | `response-action` built and used: mr-boss/screen/Sales.xml:169-171, Admin.xml:70; target screens are 61 and 62 lines (Sales/LogNote.xml, Maintenance/LogNote.xml) | mr-boss/skill/case-summary.md "After" tells the agent to offer posting the summary as a note; screen/CustomerService.xml declares no `response-action`, so the user copies and pastes | One `response-action` row and a small note screen over the case's existing note transition | S | M | Partly planned: design-crosscut.md:527-528 (response actions per app); CS row in :511-523 lists skills only |
| B-7 | Log a call from the call itself, with its transcript summed up | Transcript of a call or recording: mr-moqui/runtime/components/base/framework/service/org/moqui/call/CallTranscriptServices.xml:54-70; summary: CallTranscripts.js:704-727. Voicemail already flows: mr-boss/service/ironstone/sales/SalesComms.js:383 | SalesComms.js:371-395 `logCall` never reads `callSessionId`; mr-boss/plan/impl-sales.md:6341 records "Log call there has no caller's number or account preset" | Pass `callSessionId` from the call action, read the transcript document, preset the summary | S | M | Partly planned: design-sales.md:2631-2632 lists call summaries as a later row; the hand-over of the transcript is not planned |
| B-8 | Suggest a case's type and priority on mail intake | `run#Classify` (text, 2 to 50 labels): mr-moqui/.../service/org/moqui/agent/AiTaskServices.xml:66-83. The labels exist per queue | mr-mantle/service/mantle/request/Channels.js:719 takes the route's fixed type or the queue's first offered type; :732 priority is `route?.defaultPriority ?? 5`; text at :721-727 | An async classify after the case is made, kept as a suggestion the agent accepts (fields mr-mantle/entity/request/RequestEntities.xml:61, :66) | M | M | Unplanned: grepped design- and impl-customer-service.md for `classif`, `AiTask`, `triage`; only Sales names `run#Classify`, for lead scoring, later (design-sales.md:2625) |
| B-9 | "Draft from record" for product copy | `run#Generate`: AiTaskServices.xml:121. The edit form exists: mr-boss/screen/Shared/DocumentDetail.xml:215 (text area), :23-26 (save by store#CatalogContent) | No caller of `run#Generate` in mr-boss, mr-mantle, mr-marble or mr-pass | One transition without a transaction and one button that fills the text area | S | M | Planned in design only: design-commerce.md:190-193; impl-commerce.md has no line for it (grepped `Draft from record`, `run#Generate`, `W09`) |
| B-10 | Chart panel in MCP hosts for BOSS's Insights queries | Panel and its hook: mr-moqui/.../framework/data/AgentTypeData.xml:340-344 (`uiResourceUri="ui://moqui/report-chart"`); it draws `out.frames` and `out.range` (framework/template/mcp-app/report-chart.js:163-167) | mr-boss/data/BossSetupData13SettingsAndOperations.xml:118-126: three MCP tools, no `uiResourceUri`; service/ironstone/insights/AssistServices.xml:92-118 returns columns and rows, not frames | Add `frames` to the answer of run#OperationsQuery and set the attribute on one row | S | M | Unplanned: grepped mr-boss/plan design-*.md and impl-*.md for `uiResourceUri`, `report-chart` |
| B-11 | Knowledge search by meaning | Hybrid retrieval in the facade: mr-moqui/docs/dev/JS-Core-API.md:1233; one caller shows it: mr-mantle/service/mantle/search/UniversalSearchServices.xml:204-208, offered at mr-boss/screen/Commons/Search.xml:64 | mr-moqui/.../service/org/moqui/resource/WikiServices.xml:3718 searches by word prefix only; it feeds Knowledge search (mr-boss/service/ironstone/commons/KnowledgeServices.xml:489) and the page the people-policy-question skill works on | A `retrieval` parameter on search#WikiPages, set by the Knowledge search when the embedder is there | S | M | Unplanned: grepped mr-moqui/plans and plans/archive for `search#WikiPages`, wiki with semantic or hybrid |
| B-12 | Find by meaning (Ctrl+F) on long pages | mr-moqui/.../webroot/screen/webroot/js/MoquiFind.js:1-12, /find/rank (webroot/screen/webroot/find.xml:3), guide mr-moqui/docs/ui/Semantic-Find.md:9-15 | Loaded by no page: not among the shell's scripts (webroot/screen/webroot/qapps.xml:593-606) and no `find.attach` call outside tests in any repository | Add the script and one `attach` on the content root for Knowledge pages, case conversations and the docs viewer | S | M | Unplanned: plans name it only as a user of the embedder (plans/archive/Machine-Learning.md:82, :328) |
| B-13 | Let the agent read a screen's help page | 177 rows in mr-boss/data/BossScreenDocumentData.xml (e.g. :96-102), served to people by mr-moqui/crates/moqui-core/src/screen/saved_finds.rs:1243-1321 | No mention of `ScreenDocument` in mr-moqui/crates/moqui-llm/src (grep, no match) | Name the help pages in the `screen` tool's page answer and serve them as a `moqui://` resource | M | M | Unplanned: grepped Future-Plans.md, Remaining-Work.md, LLM-A2A-Assist*.md for `ScreenDocument` |
| B-14 | App chat commands (order status, stock on hand, case status) | Registered commands: mr-moqui/docs/tools/Chat-Commands.md:31-75, whose own example is an order status command | Only framework/data/ChatCommandData.xml seeds `moqui.chat.ChatCommand`; no app does (grepped mr-boss, mr-mantle, mr-marble, mr-pass) | One seed row and a service of about ten lines per command, over the read services of B-5 | S | L | Unplanned: grepped Future-Plans.md, Remaining-Work.md, mr-boss/plan for `chat command`, `ChatCommand` |
| B-15 | One seeded, paused trigger with an agent that serves jobs | Triggers by cron or by document: AgentEntities.xml:734; feed AgentTypeData.xml:404; inbox topic :256. About 42 documents can be named today (MantleRequest, MantleInvoice, MantleOrder, BossMaintenanceWorkOrder) | No `AgentTrigger` or `AgentDefinition` seeded by any app; the one general agent does not serve jobs (AgentTypeData.xml:412-415, `surfaces="drawer,chat,tui"`) | Demo data: an agent with the `job` surface and a paused weekly digest (overdue receivables, late POs) to the inbox | M | M | Unplanned: mr-boss/plan/design-admin.md:948, :1022 treat triggers as owner records only |
| B-16 | Constitution's sales notes for Commerce screens | Domain mapping rows: BossSetupSalesData.xml:653-654; Marble too (mr-marble/data/ZmeMarbleErpSetupData.xml:61-62) | No `AgentScreenDomain` row for /apps/Commerce, where carts, promotions and store orders are handled | One seed row | S | L | Unplanned: grepped mr-boss/plan/*.md for `AgentScreenDomain`, no match |

## 3. Details

**B-1, procedure skills.** A skill is what makes the agent good at a task that spans screens: it names the pages,
the order of steps, what the user must press themselves, and the write risk. BOSS has 24, all in the nine apps
that were designed with an Assist section. The six apps where the steps are longest and the cost of a wrong step
is highest have none: closing a month, reconciling a statement, receiving against a PO, picking and shipping.
The steps are already written for people, screen by screen, in `mr-boss/docs/screen/accounting` (12 files),
`warehouse` (12), `purchasing` (5), `projects` (4), `manufacturing` (2) and `products` (1). A skill is a
shorter, second-person cut of the same text with front matter. Each one also gives a chip on its screens for free
(Assist.md:563-598, source `skill`) and a slash command in MCP hosts (mr-moqui/docs/ai/MCP.md:292-314). Marble's
five legacy skills cover payment, bill, receipt and order steps but point at /apps/marble, so they do not load on
BOSS pages. Suggested first twelve: period close, bank reconciliation, payment run, apply a payment, bill
approval and hold, invoice match, receive, put away, pick, pack and ship, new work order, timesheet approval.
The skill check script should run in the test suite afterwards: it found the present set clean.

**B-2, chips.** A chip costs one XML row and tells the user what Assist is good for on that page. Sales has six,
People five, Commerce five. The seven bare apps open Assist to an empty prompt on an invoice, a PO or a work
order. Good first rows: "Why is this invoice unpaid?", "Summarize this supplier's open orders", "What is short
for this work order?", "What changed on this project this week?". Each is answered through `screen` and `data`
with no new service. Comms needs a word of care: mail and chat bodies are other people's text, so its chips
should be about the open thread only.

**B-3, read the bill.** This is the same job as the expense receipt, which works today: extract text from the
stored file, ask `run#Extract` for a fixed field map, show the values for review. A bill has four header fields
the service already takes. Supplier matching by name can wait; the supplier is usually chosen before upload.
Lines are the larger job and belong to the planned intake work (impl-purchasing.md:3677). Scanned images need
OCR, which is not built (mr-moqui/plans/Remaining-Work.md:296), so the first cut covers PDF bills with a text
layer, as receipts do. Depends on nothing in the data model refactor, except that the bill's file is kept as
record content: if RecordContent changes, the text source line changes with it.

**B-5, first read tools, and what they honestly add.** Without an exposure an agent is not blind. `screen`
drives the user's own pages as the user, `data path=... list=...` reads any XML `form-list` (nearly all BOSS
lists are XML: Accounting 89 of 134 screens hold one, Warehouse 57 of 88, Purchasing 33 of 53), `search` hits
each app's palette provider and `discover` says what is ready, needs approval or is off
(mr-moqui/crates/moqui-llm/src/tools/mod.rs:15-33, data.rs:15-33, search.rs:15-23). So the plan rule
(design-crosscut.md:528-529) is sound for writes and for the Assist drawer. What a read exposure adds is narrower:
one call with computed totals in place of search, open, read; a named, typed tool in the catalog of an MCP
client, where there is no page context and each `screen` step is a round trip; and an answer that does not
depend on a list's page size. Insights already serves cross-app numbers this way with eight tools. The cost per
app is what Sales paid: one `artifactGroups` block granting the service to the app's groups with its filter
sets, and one row per tool. Candidates, each with a description, typed parameters and its own permission and
organization check (`appRoot` is optional, mr-boss/service/ironstone/purchasing/Purchasing.js:322):

| App | Service | Line | Answers |
|---|---|---|---|
| Accounting | accounting/HomeServices get#Summary | :16 | due receivables and payables, bank balance, my work |
| Accounting | accounting/ReceivableServices find#Invoices | :50 | which invoices are overdue |
| Accounting | accounting/PayableScreenServices find#Bills | :17 | which bills are held or due |
| Purchasing | purchasing/OrderServices find#PurchaseOrders | :21 | POs by view: approval, late, held, unbilled |
| Purchasing | purchasing/ReceiptServices find#ExpectedReceipts | :21 | what arrives this week |
| Warehouse | warehouse/InventoryServices find#Assets | :35 | on hand and available by product, lot, location |
| Projects | projects/WorkItemServices find#WorkItems | :26 | open work by project or person |
| Projects | projects/TimeServices find#TimesheetRows | :505 | time awaiting approval |
| Products | products/CatalogServices find#ProductPrices | :463 | price of a product |
| Manufacturing | manufacturing/HomeServices get#Home | :20 | open, late and short work at a plant |

If the rule is kept as written, the smaller step is to set these as `exposeMcp` only, since the drawer has the
screens.

**B-8, case type on intake.** Depends on the data model review's request and communication work only in that the
suggestion should be stored where the refactored case keeps its type; say so when it is scheduled. The model
call must be async, because intake runs in a transaction (Assist.md:1766-1791).

**B-13, help pages for the agent.** This is the general form of B-1: instead of rewriting help as skills, give
the agent the help. It is M because it is a Rust change in `moqui-llm` plus a resource kind, and the plan for MCP
resources left screens out on purpose (mr-moqui/plans/archive/MCP-Resources-Prompts-Apps.md:134-139). B-1 gets
most of the value with no framework change. Do B-1 first; B-13 then covers the long tail of 80 files.

**B-15, a seeded trigger.** Triggers are the only way an agent acts without a person asking, and nothing in the
demo or setup data shows one. The seed agent cannot run one, since it does not serve the `job` surface, and the
same gap stops agent evals' experiments (mr-moqui/docs/tools/Monitoring.md:357-385). One agent row with `job`,
read-only tools and a paused cron trigger gives administrators a working pattern to copy.

## 4. Inventory

### Coverage per BOSS app

Chips = `assist-prompt` rows in `mr-boss/screen/<App>.xml`. Actions = `response-action` rows. Skills from
`mr-boss/skill/`. Tools = `AgentToolExposure` rows in `mr-boss/data/`. No app seeds an `AgentSuggestedPrompt`,
an `AgentTrigger`, an `AgentDefinition` or a chat command.

| App | Screens | Chips | Actions | Skills | Tools | AI tasks | Evidence |
|---|---|---|---|---|---|---|---|
| Accounting | 134 | 0 | 0 | 0 | 0 | 0 | screen/Accounting.xml |
| Admin | n/c | 3 | 1 | 3 (invite-staff, offboard-user, reset-factor) | 2 | 0 | Admin.xml:70; BossSetupData07, 08 |
| Commerce | n/c | 5 | 1 | 3 (cart-recovery, channel-retry, store-readiness) | 0 by plan | 0 | Commerce.xml:61-74 |
| Commons | n/c | 1 | 0 | 1 (people-policy-question) | 0 | 0 | Commons.xml:129 |
| Comms | n/c | 0 | 0 | 0 | 0 (5 framework chat tools, MCP only) | 0 | AgentTypeData.xml:320-336 |
| Customer Service | n/c | 0 (2 from skills) | 0 | 2 (case-reply, case-summary) | 0 | 0 | sales domain: BossSetupSalesData.xml:654 |
| Insights | n/c | 3 | 1 | 1 (insights-analyst) | 8 | 0 | Insights.xml:112-118; BossSetupData13:98-129 |
| Maintenance | n/c | 3 | 2 | 3 | 0 | 0 | Maintenance.xml:145-149 |
| Manufacturing | 69 | 0 | 0 | 0 | 0 | 0 | screen/Manufacturing.xml |
| Marketing | n/c | 3 | 2 | 3 | 2 | 0 | Marketing.xml:180-186 |
| People | n/c | 5 | 2 | 5 | 2 (assistant only, by plan) | 1 (expense receipt) | People.xml:191-243; BossSetupData15 |
| Products | 43 | 0 | 0 | 0 | 0 | 0 | screen/Products.xml |
| Projects | 113 | 0 | 0 | 0 | 0 | 0 | screen/Projects.xml |
| Purchasing | 53 | 0 | 0 | 0 | 0 | 0 | screen/Purchasing.xml |
| Sales | n/c | 6 | 2 | 4 | 7 (4 pipeline, 3 quote) | 0 | Sales.xml:156-171; BossSetupSalesData.xml:328-421 |
| Warehouse | 88 | 0 | 0 | 0 | 0 | 0 | screen/Warehouse.xml |

n/c = screens not counted. Marble: 6 skills, 2 domain rows, no chips, no tools. PASS: none of any kind (its
users are external and never hold `AgentUse`). Mantle: 4 skills, no tools.

### Tools surveyed

| Tool | Where built | Used by | Not used by |
|---|---|---|---|
| Service exposures | AgentEntities.xml:116-139 | 28 rows: framework 7 (AgentTypeData.xml:295-344), BOSS 21 in 5 apps | Mantle, Marble, PASS, 11 BOSS apps |
| Procedure skills | moqui-llm skills | BOSS 24, Mantle 4, Marble 6 | 7 BOSS apps, PASS |
| `assist-prompt`, `response-action` | Assist.md:563-598 | 8 BOSS app roots (29 chips, 11 actions) | 8 BOSS app roots, Marble |
| `AgentSuggestedPrompt` rows | AgentEntities.xml:718 | none (an administrator's table) | all |
| AI tasks (`run#Extract` and the rest) | AiTaskServices.xml:30-121 | 1: Expense.js:508-540 | everything else |
| `propose#AiFieldValue` ("Update with AI") | AiTaskServices.xml:184-209 | tests only (mr-mantle/test/humanres/Recruiting.spec.js:391) | no screen in any app; no button in webroot |
| Inline text actions | rich-text field | every rich-text field | n/a |
| `ai-opt-out` | Assist.md:99-127 | not counted | not checked per app |
| Triggers, inbox, workers | AgentEntities.xml:734-774 | none seeded | all apps |
| Chat members (agents in rooms) | Assist.md:1583-1631 | framework | no app agent |
| Chat commands | Chat-Commands.md:31-75 | framework set | all apps |
| MCP tools | MCP.md:181-236 | 5 general, 6 framework services, BOSS 8 (Insights 5, Sales find opportunities and find quotes, Admin readiness) | Accounting, Purchasing, Warehouse, Projects, Manufacturing, Products, Marketing, People |
| MCP prompts | MCP.md:292-314 | automatic: every procedure skill | apps without skills |
| MCP resources | MCP.md:321-327 | skill, constitution, wiki, drive, report | business records, help pages |
| MCP Apps | MCP.md:347-385 | report chart on 1 framework tool; record card on `screen` | BOSS Insights tools |
| A2A | A2A.md:19-45; a2a/card.rs:225-254 | none: seed agents are not exposed | all |
| Constitution domains | Constitution.md:131-137 | `dev`, `sales` notes; 4 screen prefixes mapped | other domains have no notes |
| Semantic find (page) | MoquiFind.js | none | all |
| Hybrid search | JS-Core-API.md:1233 | 1: Commons Search | Knowledge search; palette and lookups by design |
| Call transcripts | CallTranscriptServices.xml:34-233 | Comms call screen; voicemail text in Sales and CS | Sales log call, CS case from a call |
| Agent evals | Monitoring.md:357-385 | none seeded | all apps |
| `ec.ml` | JS-ML.md | built-in model scripts | apps, by design |

Skill check (script): 28 exposures and 7364 services read; every service a skill names is defined; every tool a
BOSS skill names exists; three BOSS skills name a service only as the source of what the screen shows; the Mantle
and Marble skills name no exposed service (B-4). The script does not follow screens mounted from another
component, so it reports the two Comms call screens of sales-log-call as missing; they are mounted at
mr-boss/screen/Comms.xml:37.

## 5. Bigger, not easy

- "Update with AI" on a field: the service is built, but no widget or button calls it anywhere, so the first
  use needs a new form control (fits: SalesOpportunity nextStep, mr-mantle/entity/sales/NeedAndOpportunityAndPolicyAndQuoteEntities.xml:55).
- Business records as MCP resources: left out on purpose (MCP-Resources-Prompts-Apps.md:136-137).
- Reading scanned bills and receipts: needs image input for `run#Extract` (Remaining-Work.md:296).
- AI classification as a mail rule condition: a new rule condition type and its editor.
- Constitution notes for accounting, people and purchasing: editorial work, then one mapping row each.
- A search document for voicemail and call transcript text: a new DataDocument and its access rule.
- A2A skills generated from procedure skills, and an app agent exposed over A2A: needs a product decision first.
- Bill lines, supplier matching and three-way match from a read bill: the planned intake work.
- Seeded eval datasets per skill ("called the right tool"): needs B-15's job agent, then test content per skill.

## 6. Checked and left alone

- Forum moderation was a lead as an AI task caller: there is none. mr-pass has no `ec.llm` or AI task call.
- `ec.ml` has no app caller: it is the model script API, not an app API.
- The MCP record card belongs to `screen` for every record; there is nothing to register per record type.
- MCP prompts need no work: each procedure skill is one already.
- HR and payroll tools are assistant only, by plan (design-crosscut.md:530); Marketing's two and Admin's user
  find are assistant only as well (not checked why).
- Commerce has no exposures by a stated decision (design-commerce.md:193-194).
- Customer Service has no chip rows, but its two skills give chips on the case screens.
- BOSS Admin has no agent settings screens; it links to System (mr-boss/screen/Admin/Agents/AgentsHome.xml:15-21).
- Palette and record lookups search by word (PaletteServices.xml:488, comms/InboxServices.xml:962): right for
  type-ahead.
- Insights users already hold the report resources (BossSetupData07InsightsAndAdminAccess.xml:89-127).
- The seed `assist` agent is not exposed over A2A and does not serve jobs: a safe default, see B-15.
- Skill front matter `services:` sets write risk only (mr-moqui/crates/moqui-llm/src/skills/mod.rs:1128-1150);
  naming a service there is not a fault.
- Commerce.xml and Admin.xml "Log as note" actions exist; among apps with skills only Customer Service and
  Commons lack one, and Commons' skill answers a question, with nothing to log.

## 7. Not checked

- Gateway.md, Connect-Claude.md, Agent-Code.md and Built-In-Models.md beyond their headings; the Assist presenter.
- Live behaviour: no server was run, so no tool call, chip or panel was seen working.
- Screen counts for ten apps (marked n/c); `ai-opt-out` use per app.
- Which service lists manufacturing work orders (only the plant summary was read).
- Product description fields in Mantle's entities; whether ironstone/products/Catalog.js:425 and
  mantle/product/ShopCatalog.js:584 pass a retrieval mode.
- mr-boss/plan/design-insights.md and the Assist sections of the impl files beyond the greps named in the table.
- mr-home, mr-three and mr-l10n plans; Marble and PASS screens in depth.
- Whether each line cited from the help docs still matches its screen (the docs were taken as current).
- The chip and action totals in the tools table are sums of the per-app counts, not a separate count.
