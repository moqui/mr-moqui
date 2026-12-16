# MR Moqui stack: gotcha review

Date: 2026-12-14. Read-only review; nothing was built, pushed or changed in any repository. The one thing run was a
throwaway local Postgres 16 to compare LIKE with the full-text rewrite.

| Repository | Commit (Dec 14) | Layer |
|---|---|---|
| mr-moqui | 8f4ff59 | tools: Rust crates, framework, tools, webroot, basic-comms, dev-aide |
| mr-mantle | 19a8e93 | logic (no screens) |
| mr-boss | 10e5445 | app services and UI |
| mr-marble | 89e9ce2 | UI (Simple Screens) |
| mr-pass | 0ae3502 | public UI |

David's three questions (Dec 14):
1. Defaults that require workarounds in many screens, or common practices in screens that could become defaults.
2. Overly overloaded functions, parameters, config fields and the like.
3. Is there any value in LIKE rather than full-text search on columns with a full-text index? If so, separate them;
   otherwise keep as is, perhaps with an optional "LIKE++".

This builds on the redundancy review (plans/proposals/Redundancy-*.md) and plans/archive/Data-Model-Review.md. Overlaps are
cited by id; what those reviews decide is skipped.

## How to read this

- Each id points to its part file, where the evidence (file:line), proposal, size and risk are:
  - `A1-*`: [parts/A1-list-form-defaults.md](parts/A1-list-form-defaults.md), list, form and input defaults.
  - `A2-*`: [parts/A2-screen-practices.md](parts/A2-screen-practices.md), screen actions, transitions and structure.
  - `B1-*`: [parts/B1-tool-overloads.md](parts/B1-tool-overloads.md), overloads in mr-moqui (schemas, conf, script API).
  - `B2-*`: [parts/B2-app-overloads.md](parts/B2-app-overloads.md), overloads in Mantle, BOSS, Marble and PASS services.
  - `C-*`: [parts/C-like-vs-fts.md](parts/C-like-vs-fts.md), LIKE versus full text, with the Postgres test in
    [like-fts/results.md](like-fts/results.md) (script like_vs_fts.py beside it).
- Size: S a few files, M a module or a pattern in one component, L a pattern across components.
- The raw counts are in [scan/gotcha-scan.md](scan/gotcha-scan.md) (rerun: `python3 -I scan/scan.py OUTDIR <the five
  repo roots>`); the plan with the early finds is [plan.md](plan.md).
- Every file:line in the parts was read by the agent that wrote it. I re-read six: B2-1 (the bulk call drops
  `operation` and `thruDate`), A2-3 (transition `<actions>` are not guarded by the service-call's error), B1-1 (the
  BOSS `paginate="${!outageTab}"`), B1-8 (`setup` in the read-only verbs), A2-9 (`return error="true" message=""`) and
  the Assist drawer search in C-2. All six held.

## Fix first

Ranked by what a wrong answer, a silent failure or a bypass costs a user, then by how many sites a fix removes.

1. **B2-1, bulk "End existing row" ends nothing and says it worked (behavior, S).** BOSS Products > bulk catalog action
   sends `operation=expire` and `thruDate`; `bulk#Products` forwards them to Mantle's `ensure#CatalogAssignment`,
   which declares neither, so they are dropped. The assignment comes back unchanged (or a new one is made) and the
   screen reports "N products updated". Fix: call the expire path, or refuse `expire` in bulk.
2. **A2-3, success messages after a failed write (behavior, S, framework).** A transition's `<actions>` run even when
   its own `service-call` failed (render.rs guards only `service_actions`). 39 unguarded `<message type="success">`
   show success beside the error, e.g. "Access token revoked" in BOSS Settings > Account; the dev-tool screen template
   seeds the same shape into every new tool screen; 152 sites guard it by hand. Fix in one place: skip a transition's
   actions when its service-call left an error (or generate the guard in XmlActions.js).
3. **B2-5, a party contact service that also re-points order and shipment addresses (security, M).**
   `store#PartyContactInfo` with `orderId` or `shipmentId` rewrites order-part and route-segment addresses without an
   order or shipment authority check, and `partyId` defaults to the caller. Marble's My Account was patched
   (SEC-RTE-81); Marble's party edit transition still passes the whole request. Not checked: who reaches that screen.
   Fix: split the order and shipment writes into their own services with their own checks. Needs a security read.
4. **B1-2, `EntityFind.condition(map)` can drop a scope check (security, M).** The map form drops keys that are not
   fields, and with `one()` and the whole primary key it also drops non-key entries, so a scope field put in the key
   map stops filtering. 1,511 map calls, 389 with `.one()` on the same line, not read one by one. Fix: refuse (or at
   least warn on) dropped entries; then grep the 389.
5. **A1-2, A1-3, A1-4, `paginate` does not paginate; main lists load whole tables (performance, M).** The Rust
   form-list never pages; `paginate` only hides a page bar that a service's `{list}Count` turns on. About 1,263 of the
   1,763 `paginate="false"` lists have no page keys at all, so the attribute does nothing there. Some main lists load
   every row of growing tables: all invoices (BOSS Projects > Billing > Invoices), all timesheets, all categories.
   55 screens set `xRowsCount = xRows.length` for a caption, which switches the bar on, so they need
   `paginate="false"` to hide it. Fix: a row cap and a warning for an unpaged list over N rows; page the named lists;
   document the page keys as reserved.
6. **C-6, pickers that limit first and filter after (behavior, S).** BOSS Customer Service reads the newest 30 orders
   (also cases, return orders, agreements, invoices) and then filters by the typed term, so an older order number
   finds nothing. Also Maintenance.js and Mantle SalesForecasts.js. The house rule forbids it. Fix: the term goes in
   the find before the limit.
7. **C-1, C-2, the LIKE-to-full-text rewrite (behavior, S).** The one live caller is the Assist conversation drawer,
   searched as you type: "or" finds a conversation, "ord" loses it, "order" finds it again; "the" and "for" find
   nothing; "1234" misses "INV-1234". Fix: per-word ignore-case LIKE there, and the decision in the answer to
   question 3 below.
8. **A2-1, A2-2, the optional call (workaround, L, the biggest by count).** 982 service calls in screens are
   `ignore-error="true" transaction="force-new"`, 465 then call `clearErrors()` by hand, plus 195 pushErrors/try
   blocks and 63 `AdminCalls.read`. The cause: one leftover error replaces the section's widgets with raw error text,
   and every later service call is skipped with only a warn log. ignore-error also leaves validation errors, wipes
   errors from before the call, and makes "not yours" look like "the database failed". Fix: an `optional="true"` call
   mode (own transaction, push and pop errors, refusal reason in a field, a page warning on a real fault), and a
   section fail state instead of raw error text. Then remove the three spellings.
9. **B1-1, expression support decided by each renderer (behavior in the terminal, M).** The TUI writes
   `container-box type` and `link btn-type` raw, so 32 computed tones are lost there; `form-list paginate="${...}"` is
   never expanded by any renderer, so BOSS's `paginate="${!outageTab}"` can never turn paging off. Fix: one attribute
   reader per schema type shared by the renderers; a two-line TUI fix now.
10. **A2-4, transition `read-only` does seven jobs (behavior, S).** Documented as one thing; it also sets authz view or
    update, skips the write gate and cross-site check, and picks GET or POST for links. A reading transition without
    it, opened by an anchor link, gets a 400: five links, among them the Ship screen's label PDF. Fix: `method="get"`
    implies read-only (391 of 393 GET transitions already say both), a lint, and the schema doc.
11. **B1-8, `setup` services taken as read-only (hidden behavior, S).** The server-static screen check treats every
    `setup#` verb as read-only, but setup#AcmeName orders a certificate, setup#GitLfs, setup#UserAuthcFactorTotp and
    two more write. Fix: drop `setup` from the verb list; mark read-only setup services explicitly.
12. **B2-6, "remove this row" spelled 8 ways (behavior, S).** 61 services; `remove` is untyped in 11, and 3 of those
    honor only `'Y'`, so a script passing `remove: true` saves instead of removing. Fix: type them `Boolean`.
13. **A2-9, `<return error="true"/>` with an empty message refuses nothing (S).** It is a plain return; Marble's
    ViewReport uses it for a group check (ViewReport.xml:29). Not checked: what the section's widgets then show. Fix:
    no message means a generic refusal.

## Answer to question 3: LIKE versus full text

Yes, LIKE has value on full-text columns, and the two should be separated (option b).

- Only two production fields are `text-fts`: AgentConversation.searchText and AgentSkill.body (framework
  AgentEntities.xml). Mantle, BOSS, Marble and PASS have none. Nothing queries AgentSkill.body (skills are scored in
  memory), so its generated column and GIN index are unused (C-3).
- On a `text-fts` field, `like` silently becomes "every word of 3+ letters is a whole stemmed token AND a substring"
  (crates/moqui-db/src/sql/condition.rs:825-887, Java's FtsSql). Tested on Postgres 16 against ignore-case LIKE: it
  loses part of a word (%ord%, "Reorder" for %order%), stop words (%the% and %for% match nothing), digits in a token
  (%1234% misses INV-1234), domains (%example.com%), snake_case (the `_` is stripped), apostrophes, the tail of a
  hyphenated code, and an escaped %. It gains only word order and a dropped end anchor. So it is a subset of a
  per-word LIKE, faster on big tables, and never better for recall.
- Recommendation:
  - `like` stays SQL LIKE everywhere. Keep Java's rewrite only behind a database attribute, off by default, for parity.
  - Full text becomes an explicit operator with its own name (`matches` already means a regular expression elsewhere,
    C-9) and the search facade's match kinds (term, prefix, phrase), usable from XML, JS, REST and text-find.
  - AgentSkill.body becomes text-very-long; the Assist drawer search uses per-word LIKE (C-2).
  - The "LIKE++" worth building is not "full text OR LIKE" (that equals per-word LIKE, at more cost). It is a framework
    `contains` operator: escaped, ignore case, every word in any order, with `ESCAPE` emitted per dialect (C-7), plus an
    optional trigram index for the few large tables with leading-% LIKE (C-10).
  - No Mantle field needs `text-fts`: the search facade already indexes the growing free text (communication events,
    documents). The gap is Mantle's internal inbox, which LIKEs CommunicationEvent bodies the facade indexes, so one
    merged inbox matches two ways (C-5). Record notes stay LIKE on purpose, but need a limit (C-11).
- Elsewhere, about 776 LIKE lines: ids and codes 359, names 291, free text 57; LIKE is right for the first two. LIKE
  escaping is done four ways and about 206 lines build `%term%` unescaped, text-find `contains` included (C-7,
  overlaps redundancy B2-16 and C1-10).
- Docs: fts-style promises SQL Server, Oracle and H2 full text and a LIKE fallback; the code does Postgres and MySQL,
  and a missing tsvector column fails the find (C-8).

## Defaults to flip or infer (question 1)

Cheap, many sites, low risk. Each would let thousands of attributes go.

| Id | Default now | Written on | Proposal |
|---|---|---|---|
| A1-1 | form-list `skip-form` false | 2,338 of 2,652 lists (all with no transition) | Infer: no transition means no row form (the TUI already does) |
| A1-7 | dynamic-options `server-search` false, `min-length` 1 | 1,703 of 2,029 write true and 0, as the house rule says | Flip both; ~115 closed lists write the old values |
| A1-6 | drop-down `allow-empty` false, which also adds "Please select" and silently picks the first option | 3,111 of 5,124 write true (556 of 595 in header fields) | Follow required, header field and multiple; never pick silently when required |
| A1-5 | form-list `header-dialog` false | 220 of 243 lists with find widgets | Default true |
| A1-9 | text-find options shown | 255 of 355 hide them; they only act on entity-find lists | Show only where the list can honor them |
| A1-8 | text-line `size` documented as 30 | 406 write size="30", which gives a narrow box; unset is full width | Fix the schema doc; text-find the same |
| A1-11 | field `align` left | 1,046 of 1,116 numeric and currency list cells write right | Right for number formats, currency and number inputs |
| A1-13 | input-type inferred for email and url, not number | 513 write number | Infer number (test a decimal comma) |
| A1-10 | sort arrows on any list | 16 lists whose service takes no order | Sort an unpaged list in the form-list, or hide the arrows |
| A1-14 | no phone columns | 1,525 lists write `columns type="mobile"` | Derive a default phone set (L) |
| A2-6 | `default-response` required | 1,753 bare `type="none"` | Make it optional; none is already the runtime's default |
| A2-7 | TUI draws a placeholder for a browser-only render-mode | 231 empty `<text type="tui">[]</text>` (overlaps C2-3) | `render-mode@tui="none"` and a better placeholder |
| A2-8 | delete links look like other links | 62 confirmed but not danger, 8 neither | `btn-type` auto: danger when the target's action is delete |
| A2-10 | `menu-image-type` url-screen | 571 write icon | Infer an icon from a name with no "/" or "." |
| A1-12, A1-15, A1-16 | number and date formats, muted label styles (8 spellings), 20 dialog widths per screen | hundreds each | House style: theme or field-type defaults, named sizes |
| A1-17 | defaults written out | 496 allow-empty="false", 229 paginate="true", ... | A "redundant default" warning in the screen lint |

## Overloads to untangle (question 2)

| Id | What | Size |
|---|---|---|
| B1-3 | `makeCondition` picks its meaning from the first argument's type; an unknown join operator silently becomes AND; 212 calls pass bare `orNull`/`ignoreCase` booleans | S |
| B1-4 | `setFields(map, true, null, null)` written ~940 times; `setAll(map)` is the documented same | S |
| B1-5 | `service-call` mixes keywords into expression slots (`in-map="true"`, `out-map="context"`); `out-map` on an async call dropped silently | S |
| B1-6, B1-7 | conf `timeout` is minutes, milliseconds or seconds by element; switches use four vocabularies; empty means off, default, never or refused | S |
| B1-9 | the attribute name `type` has about ten meanings across the screen, form and actions schemas | S |
| B1-10 | framework services with one shared 17-parameter union (UnitServices) or 23 operations in one service (edit#ConstitutionDocument) | S |
| A2-5 | `link-type` sets both GET/POST and the look; ~1,700 `anchor` restate auto | M |
| B2-2 | `store#CatalogRow`: 9 row kinds × 4 operations, each kind reading `operation` its own way; `expire` on an identifier saves | M |
| B2-3 | catalog content guesses product or category from whichever id is present; `recordKind="product"` not honored; survives the M1 content rework | M |
| B2-4 | 8 interfaces still list every implementer's outputs (define#MethodParameters 80 out × 20 services); extends redundancy B1-10 | M |
| B2-7 | id lists typed `Object` and split by hand 7 ways; the framework's List conversion does not trim | S |
| B2-8 | payment `void` listed beside the lifecycle actions but is a full unapply | S |

Checked and fine (details in the parts): Rust signatures (only 17 functions take three or more bools, all local);
`begin-transaction="false"`; menu flags; `disable-message` always paired with `disable-condition`; the pack-station
dispatcher (one permission for all actions); job-offer actions (approvals left to M5); `updateMode` values; the wide
party searches; the PASS facade; most `cache="true"` restate the entity's own setting.

## Overlaps with the earlier reviews

- Redundancy: C2-3 and C2-1 (per-mode markup; A2-7 adds the cause), B2-16 and C1-10 (LIKE escaping; C-7 adds the
  shared operator), B2-20 (forum search), B1-10 (interfaces; B2-4 extends), B2-13 (flag words; B2-6).
- Data model: M1 (catalog content; B2-3 survives it), M5 (approvals, job offers skipped), M9, D2 (id lists; B2-7 is the
  parameter side).

## Not checked

- Whether each of the ~1,263 unpaged lists is bounded (invoices, timesheets and categories were read).
- The 389 `.condition(map).one()` calls one by one for a dropped scope field (B1-2).
- Who can reach Marble's party edit screen (B2-5), and what ViewReport's widgets show after the empty return (A2-9).
- The LIKE rewrite and ESCAPE on MySQL, SQL Server, Oracle and SQLite; query plans; every LIKE line one by one.
- Desktop and mobile clients; number inputs in each locale (A1-13).
- About 15 of the 341 services with an action- or kind-like parameter were sampled.
- No patch was made: the top fixes are small, but proving them needs the mr-moqui build (22 minutes here) and the
  test suite. Say which ones you want and I can make tested patch files.
