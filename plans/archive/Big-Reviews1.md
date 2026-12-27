# Big reviews, pass 1

Archived 2026-12-27, built. What is for after 0.1.0 is in [Future-Plans](../Future-Plans.md#from-the-big-reviews), the
checks nobody has made in [Testing-Needed](../Testing-Needed.md); nothing of the plan went to Remaining-Work. The
security items are in [Security-Review2](../Security-Review2.md#state-after-the-fix-pass-of-december-16). The three reviews
it came from are beside it; they also hold findings that were left out on purpose ([section 10](#10-left-out-and-why)).

**Plan of 2026-12-16, with its [decisions](#9-decisions) made that day.** The security items were fixed on December 16, the
rest of steps 1 to 6 on December 17, and [the remainder](#12-the-remainder) on December 17 and 27. It is the large pass after [Data-Model-Review](Data-Model-Review.md): the most significant findings of three
read-only reviews of December 14 and 15, checked again and turned into work.

| Source | Letter here |
|---|---|
| [Redundancy-Review](Redundancy-Review.md) | R |
| [Gotcha-Review](Gotcha-Review.md) | G |
| [Easy-Wins-Review](Easy-Wins-Review.md) | E |

The three reviews number alike, so an id carries its review's letter: `R:B2-3`, `G:B2-1`, `E:C2-1`. An id starting with
`N` is a fault found while checking, which no review has. Work items are numbered by step: 1.1, 2.3.

**How it was made.** The data model work rewrote much of what the reviews cite, so each finding considered was read again
on 2026-12-16 at mr-moqui `7d210c1a9`, mr-mantle `7fb38761`, mr-boss `de6f9674`, mr-marble `06a33f02` and mr-pass
`6f8b905`. The five reports carry the evidence, the fix and the specs of each finding, and an item here links to its
report by name:

| Report | Covers |
|---|---|
| [Access](big-reviews1/Access.md) | Who may act or see |
| [Answers](big-reviews1/Answers.md) | One question answered several ways; services that do the wrong thing quietly |
| [Framework](big-reviews1/Framework.md) | Screen, form, entity and service behavior and defaults |
| [Consolidation](big-reviews1/Consolidation.md) | The script library, status chips and the tool layer, with the [scan scripts](big-reviews1/scan/) |
| [Joins](big-reviews1/Joins.md) | Built capabilities that no app uses |

**Everything is from reading code. Nothing was run.** "Checked twice" below means that the cited code was read a second
time for this plan. So each fault starts with a spec that fails, which is also the proof that the fault is real; if the
spec passes, the item is closed as mistaken.

Sections: [what the check changed](#1-what-the-check-changed) · [step 1, faults](#2-step-1-faults) ·
[step 2, access](#3-step-2-access) · [step 3, one answer](#4-step-3-one-answer) ·
[step 4, the framework's contract](#5-step-4-the-frameworks-contract-before-010) ·
[step 5, consolidations](#6-step-5-consolidations) · [step 6, joins](#7-step-6-joins) ·
[order and method](#8-order-and-method) · [decisions](#9-decisions) · [left out](#10-left-out-and-why) ·
[not checked](#11-not-checked) · [the remainder](#12-the-remainder).

## 1. What the check changed

Most findings stand, but a plan copied from the reviews would have been wrong in several places.

- **The service to keep is often not ready.** For about half of "one question, several answers" the service the review
  names cannot take the callers as it is. `get#PrimaryEmailAddress` would stop quotes to a customer who has only a billing
  address; `get#OrderItemTotal` rounds every currency to two decimals; `BusinessTime.js` is the one reader that ignores
  holiday calendars. Step 3 extends each service first.
- **The copied helpers are not a bug today.** There are about 1,740 copies of 25 helpers, and each agrees with its own callers.
  The different meanings matter only when the copies are merged, so step 5 replaces only copies proved equal.
- **Three findings hid something worse:**
  - The map form of a find was suspected of dropping scope fields. It does, at 23 places (1.3).
  - Status chips were counted as repeated markup. They also leave the Status column empty in 59 lists' CSV exports (1.7).
  - `paginate` was called misleading. Ten People screens show one page of their rows and no way to the next (1.10).
- **Some claims were wrong or overstated**, and their items are dropped or smaller: see [section 10](#10-left-out-and-why).

## 2. Step 1: faults

Small, independent fixes of things that are wrong today. Each is a day or less. The security ones come first.

| | Fault | Fix | From | Checked twice |
|---|---|---|---|---|
| 1.1 | **Fixed December 16.** A crafted link could run script in a signed-in user's page. Error text quotes request values, and in a qvt render it was written without escaping `{`, so Vue evaluated it. | One writer, `write_error_text` in `crates/moqui-core/src/screen/sri/sections.rs`, for every error the framework puts in a page, with tests that failed before it. | N, [Framework](big-reviews1/Framework.md) NEW-2 | Yes |
| 1.2 | **Fixed December 16**, by an error mark the path's own actions cannot clear; a failed login before the path still answers 401. **A screen's actions can erase a guard's refusal.** `always-actions` refuses a hidden record, then the screen's own actions clear the errors and it renders. Found in Marble's project repositories screen, asked for by itself. | After a guard leaves an error, run no actions of the screen or transition. `ignore-error` takes back only its own errors. | N, G:A2-1, Framework NEW-1 | Yes |
| 1.3 | **Fixed December 16** (with a milestone approval read by its kind). **A scope field in a find's map is dropped** when the map also holds the whole key: 23 sites. Erasing a forum member on one site ends their memberships on every site, and their data export lists the others. A member who knows a draft's (random) id can read or delete it. | `ForumCore.js:29` `one` sets each field on its own, which repairs 20 sites. `oneWith` at three in `ProjectServices.xml`. Correct four specs whose conditions name no field. Then the lint of 2.8. | G:B1-2, [Access](big-reviews1/Access.md) | Yes |
| 1.4 | **Fixed December 16**, with `produce#AvailableAssemblies` and the raw receipts (`receive#ShipmentProduct`, `receive#EntireShipment`); a period close also needs FISCAL_CLOSE in the books' organization. **Packing by scan skips the pack permission** and the facility check. `create#PeriodCloseAcctgTrans` posts closing entries with no posting check. | The check at the top of `pack#ShipmentProductScan` and of the period close service. | R:B1-7, Access | Yes |
| 1.5 | **Fixed December 16:** `has()` asks what is withheld first, and `systemAdmin()` is not held under a narrowed session or a withheld reach. **A permission turned off for agents still counts as held** when the user is an administrator, in Mantle and BOSS, against what [Assist](../../docs/ai/Assist.md) promises. | `ProductAccess.has()` asks first whether the permission is withheld, before it passes an administrator (Q7). | N, Access NEW-1 | Yes |
| 1.6 | **Fixed December 17** (`end#CatalogAssignment`, `ensure#CatalogAssignment`'s Through date, BOSS's bulk by operation). **Bulk "End existing row" ends nothing and reports success.** A product without the category gets it added. "Apply" drops the Through date. | `end#CatalogAssignment` in Mantle, and `thruDate` on `ensure#CatalogAssignment`. BOSS chooses by operation. | G:B2-1, [Answers](big-reviews1/Answers.md) | Yes |
| 1.7 | **Fixed December 17**, and a csv text of a render-mode goes through the cell's formula guard. **The Status column is empty in CSV exports** of 59 lists. In 10 lists XLSX writes the raw id. | `ScreenCsv.js` and `ScreenText.js` fall back to the field's value. This corrects about 45 of the 62 chips; the chip element (5.1) does the rest. | N, [Consolidation](big-reviews1/Consolidation.md) | Yes |
| 1.8 | **Fixed December 16.** **"Access token revoked" after the revoke failed.** 39 transitions show a success message beside the error. | `messageCall` in `XmlActions.js` shows no success message while an error stands. Correct the dev-tool template. | G:A2-3, Framework | Yes |
| 1.9 | **Fixed December 16:** `method="get"` is read-only; `viewOnceFile`, `exportZip` and `checkProfile` post, and a lint refuses a read-only write. **A view-once photo in Chat is lost when opened.** The view is recorded, then the file request is answered 400. Four more links fail the same way, the shipping label PDF among them. | `method="get"` implies read-only. `checkProfile` writes, so its link becomes a POST. | N, G:A2-4, Framework NEW-4 | Chat only |
| 1.10 | **Fixed December 17**, with `moqui lint --screens` refusing a paged list whose page keys are another list's. **Ten People screens show one page of rows and no way to the next**: payslips, pay runs, adjustments, hours for pay and others. | Name the page keys for the list that is shown, and lint it. | N, Framework NEW-3 | Payslips |
| 1.11 | **Fixed December 17.** **Pickers read the newest 30 and then apply the search**, so an older order is not found by its number. Six in Customer Service, three in Maintenance. | The term goes in the find. Share the helper with the organization drop-down copies (R:C1-6). | G:C-6, Answers | No |
| 1.12 | **Fixed December 17:** one overdue rule in `Aging.js` (installments counted, the start of the invoice organization's day), read by every queue. **"Overdue" starts on the due day**, not after it, and ignores installments, in Receivables, Payables, Projects and Marble. A user east of the organization's time zone is refused BOSS's aging report. | Compare with the start of the organization's day. Leave `asOfDate` empty unless the user gives one. | N, R:C1-1 (1), Answers | Receivables |
| 1.13 | **Fixed December 17:** the row is counted, and a private contact is named by its id (`EntityLib.partyName`), as decided that day. **Aging leaves out an invoice** whose party is another user's private contact, and still says it is complete. | Show the row as "Private contact" and count it. | N, Answers NEW-2 | Yes |
| 1.14 | **Fixed December 16**, with whose time an entry records (a person's own, a week's approver, a project's manager of its people, or the rate alone for TIME_ENTRY_RATE) and a timesheet of the entry's own person. **Two timers can run for one person** through REST and four Marble forms. | The rule goes in `create#TimeEntryClockIn`, with the person's row locked; it refuses and names the running entry. | R:B2-19, Answers | Yes |
| 1.15 | **The rest fixed December 17.** **Security part fixed December 16:** `create#Task` takes only one of the user's organizations, its facility's included. The rest is not started. **Smaller ones.** A conflicting document upload reports "Uploaded". Over-receiving one product hides another's shortage. A substitute's "available" counts other owners' stock. A resubmitted review comment posts twice. Forum search is case sensitive. `create#Task` accepts any organization. The party note search has no limit. `remove: true` removes nothing in four services. | As each report says. | G:B2-4, R:C1-13, R:B1-13, R:B2-10, R:B2-20, N, G:C-11, G:B2-6 | No |
| 1.16 | **Fixed December 16**, with BOSS's own escapes, the consent chips and saved print documents (`v-pre`). **Stored text can run script the same way.** `WebUtilities.encodeHtml` and the automatic escape of `.html.fancy` templates leave `{` alone, so in hand-written qvt markup a name holding `{{ }}` is an expression. About 600 places, most in BOSS; a commit's author name is one, and people outside the install choose those. BOSS's Search writes its snippets this way through `sri.encodeHtml`. No link is needed. | Proposed: both always write `{` as `&#123;`, which reads the same in HTML text and attributes, with a test for each. Text that bypasses both is looked for then. | N, found while fixing 1.1 | Yes |
| 1.17 | **Fixed December 16**, and a qvt answer is followed as JSON only when it is `application/json`. **A screen's response that begins with `define(` is run as JavaScript** by the browser (`WebrootVue.qvt.js:1351`), and an error that begins with a request value could be the whole response. No screen was found that reaches it. | Do not look for `define(` when the server marks the response as a merged qvt fragment, which it does on every one. | N, found in the review of 1.1 | Yes |

1.16 and 1.17 come first, each in a commit of its own.

## 3. Step 2: access

Who may act or see, decided in one place. The permission names are in [Access](big-reviews1/Access.md).

| | Work | Detail | Size |
|---|---|---|---|
| 2.1 | **Fixed December 16**, with Order Detail's and Shipment Detail's other address writes, a party rule for contact info (Q6 and the decisions of that day: CONTACT_ADMIN with `heldBeyond` for another user's, ADMIN_SETTINGS_MANAGE for an internal organization), payment methods checked against the stored payer and payee, and parties that must be readable. **Address changes of orders and shipments get services of their own** (G:B2-5, N) | `set#OrderPartAddress` and `set#ShipmentAddress`, each with its own permission, organization and state checks: an order edit permission for the order, so Setup and Stock lose that act, and a shipment permission until it ships (Q6). `store#PartyContactInfo`, `create#PostalAddress` and `update#PartyPostalAddress` lose their order and shipment parameters. Today a user with no order permission can change the ship-to of any order of their organizations, and the shipment of another organization can be named by id; every seeded Marble group but Make, Money and Work reaches it. `validate#PostalAddress` has the same side effect (`CarrierServices.xml:266-289`) and calls the new ones. | M |
| 2.2 | **Fixed December 16**, with the reach permissions of Mantle and BOSS sealed. **Permissions in place of groups** (R:B1-12, B2-4, C1-15, C1-4) | About 140 `isInGroup` tests. Eight permissions exist already, so there the group test is only deleted. Four are new: `PROJECT_ALL_ORGANIZATIONS`, `PUBLIC_SITE_OPERATE`, `GIT_REPOSITORY_ADMIN` and `WIKI_ANY_HTML`. A check asks for the permission through `has()`, which goes on passing ADMIN by group except for what is turned off for agents (1.5, Q7). ADMIN is granted the new ones by seed too, since the framework's own checks do not pass a group. | M |
| 2.3 | **Fixed December 16** (`managesMoney()`). **One money rule, one manager rule** (R:B2-3, C1-4) | `check#Money` replaces 11 copies in Mantle and those in BOSS. `PROJECT_MANAGE` replaces 25 tests of the BOSS group. The gap needs a user with both the client and the rate permission, which no seeded group gives. | M |
| 2.4 | **Fixed December 16:** BOSS `shared/AppAccess.js` in place of the 14 copies, always-allow over deny (Q16). **`isPermittedOwn` answers for the user even when authorization is disabled**, then one BOSS access module (R:C1-3) | Today it answers true for everyone then, so it cannot replace the 14 copies yet, and about nine callers in maps and reports rely on it wrongly. Change the framework first, then build `ironstone/shared/AppAccess.js`, where always allow wins over deny (Q16). | S + M |
| 2.5 | **Fixed December 16**, the apps' 44 sites included; `moqui lint --scripts` holds them. **A refusal is a refusal, not a fault** (R:A2) | 48 inline throws and about nine helpers carry no mark, so a user without the right gets a 500 and the client retries. Use the marked form, and lint the unmarked one. | M |
| 2.6 | **Fixed December 16** (the writer's organization on the note, the NoteWriter filters, notices), with a person's payment rule for create#Payment and the services beneath it. **Internal notes on a record two organizations share** (N) | A note on an invoice or payment stores no organization and the filter lets it through (`OrganizationFilters.xml:89`), so each side's staff read the other's. Store the writer's organization on the note, and show an internal note only to that organization's staff, on invoices, payments and orders (Q5). Orders are open to both sides today, so their filter changes too. | M |
| 2.7 | **First part fixed December 16:** one reader of the call stack in EntityLib. **The stack checks, first part** (R:B1-7, B2-2) | The two inline copies and `mantleCaller` use `EntityLib.personCall`. Replacing the stack with a scoped token at its 32 call sites, as `GroupPayment.js` now does, follows 0.1.0. | S |
| 2.8 | **Fixed December 16:** `moqui lint --scripts`. **A lint for find maps** (G:B1-2) | Refuses a literal map with a key that is not a field, or with the whole key and more in a find ending `one()`. | M |
| 2.9 | **Fixed December 16:** one line-manager reader, forum files checked by their bytes, one mail verdict (`ec.mail.authVerdict`). **Line managers, mail verdict, forum files** (R:B2-6, B2-8, B2-9) | One reader each. All three are low severity. | M each |

**With [Security-Review2](../Security-Review2.md).** Its "check first" table lists many of these. This pass fixes them, and
that review then pins its commits and reads the result (Q2). What its table should say by then:

- Close `R:C1-8` (Mantle does check it) and `R:C2-7` (it is deliberate).
- Lower `G:B2-5` from High to Medium, `R:B2-3` and `R:C1-4` from High to Low or Medium, and `R:B2-8` to Low.
- Add 1.1, 1.2, 1.5 and 2.6, and two leads that were not settled. Marble's report screens may export any data document
  (Framework NEW-5). `create#TimeEntryClockIn` and `store#TimeEntry` do not check whose time they record.

## 4. Step 3: one answer

Each row is one question that gets two answers today. The spec in the last column is written first, because the change
moves a number or an address that nothing pins. Details are in [Answers](big-reviews1/Answers.md).

| | Question | What differs today | Work | Spec first |
|---|---|---|---|---|
| 3.1 | **Fixed December 17** (`find#CollectionWork`). Who is overdue? (R:C1-2) | A customer with a late installment is dunned and fails the credit check, but is not on the collections work list. | `find#CollectionWork` over `Aging.pastDue`. | The installment case, on the list |
| 3.2 | **Fixed December 17**; Marble's two reports are Mantle's. How old is this receivable? (R:C1-1) | Marble ages by invoice date, adds currencies together and ignores installments. | Add unapplied payments, paged invoice rows and an age basis (due date by default, or invoice date) to `run#Aging` (Q9). Port Marble's two reports as its trial balance was ported. | Two currencies, a credit memo, an installment |
| 3.3 | **Fixed December 17**: only today's cost was left; Marble's valuation and reconciliation are Mantle's, without the columns Mantle does not give. What was the stock worth that day? (R:C1-12) | Marble uses today's cost and lists every organization's stock. | Show `run#InventoryValuation`. Port the reconciliation report the same way. | A revaluation after the date |
| 3.4 | **Fixed December 17**, with one set each of the open, issued and posted statuses (`InvoiceBalances.js`). What were sales? (R:C1-9, B1-9) | Marble adds EUR and USD. BOSS falls back to `'USD'`. Two reports treat written-off invoices differently. | Answer with a row for each currency in the three Mantle services, and count written-off invoices as sales (Q11). One set each of open, issued and posted invoice statuses. | Two currencies |
| 3.5 | **Fixed December 17** (`get#ReorderStates`). Are we below minimum? (R:C1-7) | The same stock reads "below" in Purchasing and "at or above" in Warehouse. | `get#ReorderStates`, one grouped read for many rules. Available to promise decides, with on hand beside it (Q10). | Reserved, held and another owner's stock |
| 3.6 | **Fixed December 17**: by the currency's digits on orders, invoices, returns and their prints; an invoice posted at two digits keeps them (`InvoiceRounding.js`, `find#PrecisionReviewRecords`). What does this order cost? (R:B1-5) | A price with three or more decimals can leave an order a cent unpaid. Currencies without two decimals round wrongly. | Round `get#OrderItemTotal` by currency, add `get#OrderTotals`, move checkout last. | A 3-decimal price, a KWD order |
| 3.7 | **Fixed December 17.** Which email does this customer get? (R:B1-6) | Six or more local rules. | Add purposes and an order to `get#PrimaryEmailAddress`, then replace the copies. | Only a billing address; two primary ones |
| 3.8 | **Fixed December 17** (`Calendar.holidayCategoryId`, `holidaysFor`). Is this a working day? (R:B2-7) | Support and production clocks run on People's holidays. | `holidaysFor` in `Schedules.js`, read by every caller. A support or production calendar names the People holiday calendar it follows; one that names none runs as today (Q12). | One day, one calendar, every reader |
| 3.9 | **Fixed December 17** (`get#UomConversionFactor`). What is this in another unit? (R:B1-4) | Six copies; they differ only in ties and the last decimals. | `get#UomConversionFactor` in the framework. | Direct, inverse, tie, none |

3.1 comes before 3.2, and 3.3 follows 3.2's pattern. 3.6 is payment code and is reviewed as such.

## 5. Step 4: the framework's contract, before 0.1.0

A schema default, a conf name or what a shared API answers is much harder to change once there is a release. The first
five rows cannot be left for later. Details are in [Framework](big-reviews1/Framework.md).

| | Change | Sites | From |
|---|---|---|---|
| 4.1 | **Fixed December 17**: nine names, not fifteen, refused at boot under the old one; the switches share the `switch` type. **Conf names say their unit.** About 15 times give none. Rename the ones MR Moqui added, with no alias (Q13), and use one vocabulary for switches. Moqui Java's names stay. | 15 | G:B1-6, B1-7 |
| 4.2 | **Fixed December 17**, with `makeContains`; the apps' 134 escaped LIKE searches are `contains` (5.2's sweep). **`like` is always SQL LIKE**, and `contains` and `begins` are find operators that escape and write `ESCAPE` for the database. The Assist drawer searches by word. The unused full-text column goes. The documented full-text styles are the ones that work. | 2 fields; 109 escaped copies, about 220 unescaped lines | G:C-1 to C-3, C-7 to C-9 |
| 4.3 | **Fixed December 17**: one resolver for every renderer, the old value written at the 188 sites that relied on it; numbers align right and a find drop-down may be empty. **Form defaults follow what nearly every screen writes**: `skip-form` inferred from no transition; `header-dialog`, `server-search` and `min-length` flipped; `allow-empty` true in find fields; formatted numbers aligned right. | 2,592 / 222 / 1,943 attributes | G:A1-1, A1-5 to A1-8, A1-11 |
| 4.4 | **Fixed December 17**, with 4.3. **Opening a picker chooses nothing.** Today opening a server-search drop-down sets its first row as the value (Q14). | 503 | G:A1-6 |
| 4.5 | **Fixed December 17.** **Errors where there were none**: an unknown join operator (today it becomes AND) and an `out-map` on an async call. `${}` is read in the same attributes by every renderer. | Few | G:B1-1, B1-3, B1-5 |
| 4.6 | **Fixed December 17** (`core/service/optional.rs`); an optional call is never a multi call. **An optional call**: `optional="true"` and `failure-field` on `service-call`. It has its own transaction, takes back only its own errors, and tells a refusal from a fault. | 982 calls can move to it over time | G:A2-1 |
| 4.7 | **Fixed December 17**: the box in every mode; the widgets stay only for report errors (`ec.message.addReportError`, FindDates), since a skipped guard could show what it hides. **An error does not replace the screen.** Show a message box, and keep the widgets when only validation errors stand. | One place | G:A2-2 |
| 4.8 | **Fixed December 17**, without A1-4's bar rule (decided that day). **A list that is cut says so.** Page BOSS invoices, features, feature groups and timesheets in their services. Show the limit on allocations, rates and the moderation queue. Warn in the log when a list draws many rows without page keys. No cap in the form-list itself. | 7 lists | G:A1-2 to A1-4 |

- **How a default is changed safely.** One shared helper resolves each default for all the renderers. A script lists every
  site where the old and new answers differ, and the sweep writes the old value where it must stay. One fixture test
  covers each default, and a lint reports a written value equal to the default. No app screen is rendered.
- **4.6 needs a rule first.** About 185 service throws use coded text such as `RECORD_UNAVAILABLE:` without the refusal
  mark. The optional call reads those as refusals (Q15). Web answers keep their codes until 2.5 marks them.
- **4.6 removes less than the review says.** The 461 `clearErrors()` calls that follow an `ignore-error` call do nothing
  today, so they can go without it.

## 6. Step 5: consolidations

Only the ones that repay their risk. Details are in [Consolidation](big-reviews1/Consolidation.md).

**Done December 17:** the `status-chip` element, the seeded colors, and 534 chips replaced; 21 hand chips stay, each for a reason. **5.1 Status chips and status colors (R:C2-1, C2-2; M, then a scripted sweep).** 670 chips in 458 files are written by
hand in 53 shapes. A `status-chip` element takes a text and a color, or a status id, and gives every render mode its
output. 464 chips have exactly one shape and are replaced by script, with about 100 close relatives.

Colors are seeded first: none of Mantle's 554 statuses has one. 213 statuses have one color everywhere, and the seed takes
it. The framework's guess from words disagrees with 109 of those, so the maps cannot be deleted before the seed is
there. The other 22 statuses have two or more colors today. The rule (Q8): waiting on us is `warning`, under way is `primary`,
in transit is `info`, finished well is `positive`, rejected or written off is `negative`, and cancelled, or closed with
nothing left to do, is `grey-7`.

| Status | Colors today | Seeded |
|---|---|---|
| `ApvPending`, `InvoiceReceived`, `ReqSubmitted`, `ReqReviewed`, `ReturnRequested`, `ReturnReceived`, `ReturnManResp` | warning, and info, primary, negative or grey | warning |
| `ReqInProgress`, `WeInProgress`, `WeApproved` | primary, positive, info, grey | primary |
| `ReturnShipped`, `ShipPicked`, `ShipPacked` | info, primary | info |
| `ShipShipped`, `TmshCompleted` | info, primary, positive, warning | info |
| `WeClosed` | positive, grey | grey-7 |
| `InvoiceWriteOff`, `OrderRejected` | negative, warning, grey | negative |
| `InvoiceCancelled`, `ReqCancelled`, `ShipCancelled`, `WeCancelled` | negative, grey | grey-7 |

The rule for cancelled holds for every cancelled status, so six more that have one color today become grey:
`BudgetCancelled`, `CeCancelled`, `DbjsCancelled`, `PmntCancelled`, `PrunCancelled` and `WealCancelled`. An app where a
status means something else keeps a color of its own at the call.

**Done December 17:** `ScriptLib.js`, 819 copies proved equal replaced, and a lint whose baseline only shrinks (678 entries left). **5.2 One script library (R:A1, B1-2, B1-3, B2-16, C1-10; S, then a scripted sweep).**
`component://framework/service/org/moqui/ScriptLib.js`, loaded with `ec.resource.script`. The report has the function
list with one meaning for each name. Three rules came out of the check:

- **Not globals.** A global named `text` or `number` would hide a service parameter of that name.
- **Replace only copies proved equal**, by running both over a table of inputs, and under the name the file already uses
  (`const {textOrNull: text} = lib`). No caller changes meaning. The others are listed and read by hand.
- **Some `find` copies keep authorization on**, and the library's turns it off. Those are never swapped by script.

Then a lint with a shrinking baseline keeps new copies out.

**Done December 17.** **5.3 Small ones, when their files are open.** The copied `jitter()` and the two HTTP clients (R:A3, A4), the Cargo comments
(R:A14), `moqui.t` for the browser (R:A12), the lists loose in the terminal on Commons Home and Today (R:C2-3), the
copied parameter lists with the catalog content rules (R:B1-10, G:B2-3), a locking revision helper (R:B2-17), random
record ids in product and work (R:B1-15), and a cross-check of the two redirect tables (R:B2-11).

**Done December 17.** **5.4 Sequenced ids inside forum and Smithy (R:B2-10, Q18; M).** Only records the public sees by id keep random ids: posts and
whatever else is in a public URL. Internal ones (outbox, job runs, deliveries, preferences, revisions and the like) get
sequenced ids, as the house rule says. About 60 places make these ids. Two cautions:

- **After 1.3, never before it.** Today a draft or an invitation that another member could reach is protected only because
  its id cannot be guessed.
- **An id that works as a secret stays random**: reply tokens, invitations, export and unsubscribe links. Each record is
  sorted into public, secret or internal first, and the list goes in this file. Practices-App-Dev states the exception.
- **The records, sorted** (ForumCore.js `id()` random, `seqId(entity)` sequenced):
  - **Public, random:** `CommunicationEvent` of a post or topic (topic and post URLs; Forum, ForumImport, ForumLists,
    SmithyImport, SmithyIssues, SmithyReviews); `ForumAttachment` (`download?attachmentId=`, and its file's name in the
    media root); `ForumPoll` (the topic page's `poll-<id>` and its vote form); `ForumCursor` (`?cursor=` in list URLs,
    and `page()` checks its 32-character form); `ForumDraft`, kept random because a client may name a new draft's id
    (`storeDraft` takes `draftId`), which a sequenced id could collide with.
  - **Secret, random:** `PublicSiteInvitation` (its id and token), `ForumReplyToken`, the held mail's claim token, the
    unsubscribe token of a notice, `ForumExport` (named in the archive's file name).
  - **Internal, sequenced:** `ForumOutbox`, `ForumDelivery`, `ForumJobRun` (with Tracking and the bootstrap),
    `ForumImportRun`, `ForumReviewItem`, `ForumReviewNote`, `ForumModerationAction`, `ForumSanction`, `ForumRule`,
    `ForumTopicTimer`, `ForumMailRoute`, `ForumHeldMail`, `ForumDataRequest`, `ForumTag`, `ForumBookmark`,
    `PublicAccessGrant`, `PublicDiscussionLink`, `PublicSite`, and an imported member's `UserAccount`. Each is read by
    its id only with its site and a staff, owner or member check (`site`, `staff`, `reviewStaff`, `importRow`, the
    bookmark's and notice's `partyId`), so none relied on its id being unguessable.
  - **Not record ids, left random:** an operation key or topic branch name (SmithyReviews, SmithySite), a fallback
    handle or username (ForumLists, SmithyImport), an imported upload's file name (ForumImport).

## 7. Step 6: joins

Built capabilities that no app uses. All of them still hold after the data model work.
[Security-Review2](../Security-Review2.md) decision 8 holds back those that add surface. It is read as follows
(Q2).

**Can go ahead.** One batch for each row, since the items share files.

| | Batch | Items |
|---|---|---|
| 6.1 | **Fixed December 17.** **Search opens the record**, not the raw entity editor. This takes surface away, so it goes first. | E:C2-1 |
| 6.2 | **Fixed December 17.** **Notifications.** 23 private topics sent by services are declared by no app, so approvers cannot set them at all. Then email templates for 30 topics and snooze. In the digest by default (Q17): the approvals, and work overdue or due soon (`MaintenanceDue`, `PurchaseLateReceipt`, `WarehouseCountsDue`, `TimesheetMissing`, `QualificationExpiring`, `ProductPriceExpiring`). Support's SLA warnings join only if the digest adds to the immediate notice and does not replace it. | E:D-9, A2-04, A2-03, C2-4 |
| 6.3 | **Fixed December 17**, but A1-9, most of D-10 and B-6's Use as reply. **App roots.** Quick creates in the palette, by one change in the shell and not 42 lines. Assist prompts in seven apps. Timer chip, quick creates and call context. | E:A1-2, B-2, B-6, A1-7, A1-9, D-10 |
| 6.4 | **Fixed December 17.** **Record pages.** Conversation and files on purchase orders, payments and Customer360 (bills wait for 2.6). Previews and one zip of a record's files. | E:A1-1, A1-4, A2-01, A2-06 |
| 6.5 | **Fixed December 17.** **Accounting.** Apply a payment to the oldest invoices, installment schedules, closing a year. | E:C1-2, C1-5, C1-4 |
| 6.6 | **Fixed December 17**, with every spreadsheet read bounded before calamine or IronCalc opens it; an xls is refused. **Excel and OpenDocument files in the import wizard.** | E:A2-02 |
| 6.7 | **Fixed December 17.** **Calendars** for shifts, absences, interviews and maintenance in Commons Calendar. | E:C2-2, C2-3 |
| 6.8 | **Fixed December 17.** **Skills** for Accounting, Purchasing, Warehouse, Manufacturing, Projects and Products, checked against the approval changes of December 15. | E:B-1 |
| 6.9 | **Fixed December 17.** **Dashboards and homes.** The four shipped dashboards go on Reports pages; on the homes most users would read "Not available". Recent records. | E:D-2, A1-3 |
| 6.10 | **Fixed December 17.** **External links listed with a revoke.** These links last 60 days and have no list today. | E:C2-6 |
| 6.11 | **The rest of the batch table**, by app, when that app is next open. | [Joins](big-reviews1/Joins.md) |

**Built after the security review, and before 0.1.0:** reading a supplier bill (E:B-3), bank fees from a bank line (E:C1-3), an ad hoc stock
hold (E:C1-1), un-shipping (E:C1-6), payment files (E:C1-10), the invoice dataset (E:D-1), and the other items the report
marks WAITS. That review's phase 5 reads what lands after its pin, so it reads these.

## 8. Order and method

**Place in the release.** All six steps are for 0.1.0 (Q1), and the pass goes before Security-Review2 pins its commits, since
steps 1, 2 and 4 change what that review reads. The joins that add access follow the review.

| Order | Work | Runs beside |
|---|---|---|
| 1 | Items 1.16 and 1.17, alone (1.1 is done) | |
| 2 | **Room in the budgets** (Q3): the regression suites of Mantle and BOSS are reviewed, and long scenario specs move to acceptance | 3 |
| 3 | Step 1 in three batches: the framework (1.2, 1.7 to 1.9), Mantle (1.3 to 1.5, 1.14), BOSS with its services (1.6, 1.10 to 1.13, 1.15) | Each other |
| 4 | Step 2: 2.1 first, then 2.2 with 2.3, then 2.4 and 2.5, then the rest | Step 4's framework rows (4.1, 4.2, 4.5, 4.7) |
| 5 | Step 3: receivables (3.1 to 3.3), then sales and stock (3.4, 3.5), then orders and contacts (3.6, 3.7), then 3.8 and 3.9 | 4.6, 4.8 and the module of 5.2 |
| 6 | **The sweeps, one at a time with no other branch open:** form defaults (4.3, 4.4), chips (5.1), helpers (5.2) | Nothing |
| 7 | 5.4, and step 6 by batch. 6.1 and 6.2 may go as soon as step 1 is in | Each other |
| 8 | Security-Review2, then the joins that waited for it | |

The sweeps are scripts run again on the tree of that day, so waiting costs them nothing, and a long branch beside them
would conflict in hundreds of files.

**Method**, as in the data model work:

- One batch is one worktree, with a branch in each component repository it touches. A fresh reviewer reads each batch
  before it merges, and again after fixes.
- The code was read before the last of the data model work was merged on December 16. That changed 14 of the files the
  reports cite, so a batch reads its lines again before it starts.
- A fault gets its failing spec first. A finding that cannot be made to fail is recorded here as mistaken.
- Focused specs run before each batch's commit, and the full `./moq test-framework` and `./moq test-apps` run at the end of
  each step. Client specs run where a picker or a chat screen changed.
- The state of each item is recorded in this file, and only by whoever coordinates the pass.
- Screens the desktop and mobile apps embed are built again after 1.1, 1.9 and 4.4.

**Budgets.** The final runs of the data model work raised every suite that was over to its measured time on December 16:
Mantle's is 912 s, BOSS's 459 s and the framework's 43 s. So there is no room for the specs above until long ones move to
acceptance. A budget is raised only if that does not free enough, and then with the owner's agreement. A moved spec is run
once in its new place.

## 9. Decisions

Decided by the owner on 2026-12-16.

| | Question | Decided |
|---|---|---|
| Q1 | Scope for 0.1.0 | All six steps. |
| Q2 | Security-Review2 | This pass goes first and fixes the items the two share. Joins that add no access go ahead; those that add some wait for the review. |
| Q3 | Test budgets | Move slow specs of Mantle and BOSS to acceptance first. Raise a budget only if that is not enough. |
| Q4 | The invoice PDF emailed to a project client | Stays as it is: names, rates and comments are meant to be on it. The time detail setting still turns the detail off. |
| Q5 | Internal notes on a record two of our organizations share | Seen only by the writer's organization, on invoices, payments and orders. |
| Q6 | Marble's Setup and Stock groups and an order's ship-to address | They may not change it. Stock changes the shipment's, until it ships. |
| Q7 | Groups and permissions | The four new permissions. ADMIN still passes by group, except for what is turned off for agents. |
| Q8 | Status colors | The rule in 5.1, with cancelled in grey. |
| Q9 | Marble's aging | By due date, with a choice of invoice date. The choice is in Mantle's service, so BOSS can offer it. |
| Q10 | "Below minimum" | Available to promise. |
| Q11 | Sales summaries | A row for each currency. A written-off invoice counts as a sale. |
| Q12 | People's holidays and the support and production clocks | They stop only when their calendar names the holiday calendar. |
| Q13 | Conf times with no unit | Rename MR Moqui's own, with no alias. |
| Q14 | Opening a picker | Chooses nothing, which differs from Moqui Java. |
| Q15 | Coded errors as refusals | For the optional call only. |
| Q16 | The shared BOSS access module | Always allow wins over deny, as in the framework. |
| Q17 | The digest's default topics | Approvals, and work overdue or due soon. |
| Q18 | Random ids in forum and Smithy | Only for public records. Internal ones are sequenced. |

Decided by the owner during the fix pass of 2026-12-16, for item 2.1's party rule:

| | Question | Decided |
|---|---|---|
| Q19 | An internal organization's contact information | BOSS's rule: ADMIN_SETTINGS_MANAGE and working in it. Marble's Setup group loses it. |
| Q20 | Another user's account's contact information | CONTACT_ADMIN or ADMIN_IDENTITY_MANAGE, and never an account that holds access the editor lacks (`heldBeyond`). |
| Q21 | A shipment's from and to party | A person may change them until the shipment ships, never to another internal organization than the user's. |

Chosen by the coordinator in the same pass, each with its reason in the batch's commit:

- A person's payment from one of our organizations to another party (`internal(from) && from !== to`) starts Proposed or
  Promised, by the paying organization's staff (or an ACCOUNTING_ALL_ORGANIZATIONS holder); an incoming one may be
  recorded Delivered. A system administrator keeps the legacy `create#` and `update#Payment`.
- A person who accepts an invitation stops being anyone's personal contact.
- `PostingGuard` refuses a call with no user and no Mantle service beneath it, as before.

### Decided on December 17

Asked of the owner: budgets stay until the owner sees the final times; 4.1 renames only the unit-less MR names; 1.13 names a
private contact by its id; 4.8 leaves out A1-4's bar rule. Chosen by the coordinator, each in its commit: 4.7's widgets only
for report errors; an xls refused; for the 4.3 sweep, the old value kept wherever a screen relied on it, but number alignment,
an empty find choice and 4.4's picker.

## 10. Left out, and why

**Mistaken, or not a fault now**

| Finding | Why |
|---|---|
| R:C1-8 | Mantle checks the finance permission on both paths. |
| R:C2-10 | Projects emails the same print it shows, and what it holds is intended (Q4). |
| R:C1-13 | Receipts are already in stock units. The small remainder is in 1.15. |
| R:C2-6 | The page sends no time, so the two refusals it ignores cannot happen. |
| R:B2-10, in part | A retried release does not post twice. The review comment does (1.15). |
| R:B1-2 | The enum and status reads are cached and localized. |
| R:B2-1 | A remote PASS host needs its own copy of the schemas, and specs keep the copies equal. |
| R:B1-11, B2-13 | Inline scripts can load shared helpers, so moving 352 of them changes nothing for a user. |
| G:A1-9 | The proposed rule would turn search options on for 211 fields that hide them. |

**True, but not worth the risk or the churn:** PASS on framework widgets (R:C2-13), list and card elements (R:C2-3, C2-9), one
crypto API and one catalog reader (R:A9, A10), splitting shared screens by app (R:C2-11), date filters in scripts as a
sweep (R:B1-8; about ten sites are worth it), and the two git front ends (R:B2-12).

**After 0.1.0:** dropping `postgresql_embedded` and its 22 packages (R:A5), which is every install's start path; the scoped
token in place of the stack checks (2.7); phone columns derived for lists (G:A1-14); a trigram index (G:C-10); one file
picker (R:C2-5).

**Against a plan rule:** typed agent tools where a screen does the job (E:B-5).

## 11. Not checked

- No fault was reproduced. Status codes, the erasure, the script in an error and the lost photo are from code.
- Find maps built in a variable (about 119 sites) and 237 literal maps whose entity could not be resolved.
- Callers that reach `isPermittedOwn` with authorization disabled.
- Growth of the 305 lists whose rows come from an expression.
- Number inputs by locale, LIKE escapes on sqlite, and the desktop and mobile clients beyond the shared screens.
- The easy wins' low value list. Their medium tables were checked for the service and the gap, not screen by screen.
- mr-home, mr-three and mr-l10n.

## 12. The remainder

Asked by the owner on December 17 so that nothing of this plan goes to Remaining-Work when it is archived. The owner lifted
Q2's hold for the WAITS joins: each one that adds access was built with its guard and a refusal spec, reviewed for access
first, and is named in its commit for Security-Review2's phase 5. Decided that day: 5.2's copies that differ are reconciled
only where near-equal; a production calendar's holidays are Manufacturing's resource right (never an organization's own
working-hours calendar); the framework's agent-evaluation statuses are `Aer*`; Marble's report downloads stay ADMIN's
(governed documents are refused to non-Tools users); un-ship is the Warehouse administrator's and the shipping manager's;
Payment holds are released by people with the organization check, never by Assist's tool.

**Done December 17**, merged and reviewed:
- Accounting and banking: C1-10 (bank files, guarded first), C1-3, B-3, C1-11 (proposals only, paused), D-1, C1-7 (guarded).
- Warehouse and shipping: C1-1, C1-6 (Un-deliver no longer re-sends notices), A1-10, C1-8, D-5, D-7, C1-9 (the carrier's
  correction confirmed by the user), and NEW-1's remaining gap guarded (`requirePersonAddressCheck`).
- Customer Service, Sales and contacts: B-6, C2-5, C2-11, B-7, B-8 (a retype never moves into or out of a warranty or HR
  case), D-10, C2-8, D-13, Billing invitations, D-11 (built, unwired).
- Homes, Products and Insights: A1-9, A1-6, A1-11, A1-15, A2-05, D-4, D-12, C2-7, B-9, A1-4.
- Agent and admin: B-4 (with `approve#Order`'s organization guard and `release#PersonOrderHold`), B-10, B-11, B-12, B-13,
  B-15 (paused demo trigger), `storeAllowPlain` (administrators; reset when a non-administrator moves the store), WallDisplay.
- Framework: the LLM connect timeout applied, dev-aide's git timeouts renamed, a later call leg told who is connected, 1904
  workbook dates, workbook imports in Mantle's importers and the wizard's sheet chooser, `Aer*` statuses.
- Small faults 1 to 11 of the plan of that day, among them Mantle's search no longer returning tasks of a confidential project.
- Found in review and fixed: DocumentExport and Marble's report viewer handed a governed document whole to a group member.
- Found in the final run and fixed: the client deny pattern lacked the new `draft` and `invite` verbs. Retail's new
  working-hours calendar (America/Chicago) makes Retail a Chicago organization in the demo, where it had no zone (the
  instance's default): its days, coverage ends and useful lives are counted in Chicago. Mantle's OrderProcureToPayBasicFlow
  pins Retail to UTC for its run; the warranty spec counts in Retail's zone.

**Done December 27.** The open list of December 17 was read again in the code of that day, then built in batches, each
reviewed by a fresh agent before it merged:
- **D-11, texts for notices:** a customer who agreed to texts is told by text that the order shipped, only where the
  organization has a ready sending profile for texts with the purpose Transactional. The profile gives the number, the
  quiet hours and the throttle. A consent counts for the number it was given for, and notices no longer use up the
  sign-in codes' daily count. No other notice goes by text (decided).
- **Rounding tails**, by the currency's digits: adjustments, grouped time (each entry rounded, then added), milestone
  shares, financial accounts, the 50/50 split, depreciation, shipping markups, tax of storeless orders, garnishments; BAI2
  files, whose yen and dinars were read at the wrong scale; the apps' reports, and BOSS's rate dialog, which saved 0.125 as
  0.13. The Due filter of open items goes by `Aging.overdue`. Postings of stock stay at cost precision, and fixed two-digit
  display formats stay until a screen is open.
- **Sweeps:** 488 dead `clearErrors()` by script and 35 more by hand, 553 values equal to the default (2 in widget templates stay, since
  they are not the default everywhere), the 28 `skip-form="false"`, and the typed searches that were raw or hand-escaped LIKE (4.2's second half): 105 in
  XML by script, those in scripts by hand.
- **`AdminCalls.read()` stays off the optional call** (decided): it would lose the name of the missing permission.
- **Status chips:** `look="filled"` for the 44 record ids, and 14 hand chips more are the element. Why the others stay is in
  [Practices-App-Dev](../../docs/dev/Practices-App-Dev.md).
- **Script library:** the near-equal copies are gone, 678 entries of the lint's list are 229, and those stay on purpose.
  `scripts/script-lib-copies.mjs` compares copies with the library.
- **Marble's reports** were on the report engine since December 10, a week before the list said otherwise. Its old Report Builder
  checks a governed document when it lists or opens one for editing, as its viewer does.
- **Review follow-ups:** a call leg leaves the connected list when its node's link goes down, and comes back with it; the
  connect timeout tests do not depend on a proxy setting.
- **Gaps found beside items marked fixed:** 6.2 (topics no app declared), 1.11 (lists cut before the search), 1.15 (flags that took
  only `Y`), 2.2 (group tests; `MessageLinks.js` stays, as the framework's mail crate has the same test), R:B2-14 (finds
  limited before templates were taken out), R:C1-11 (one set of open case statuses), a product's storage type, and a
  photo of a receipt read by the model bound to extract (decided). Conversation and Files were on Commerce's orders already.
