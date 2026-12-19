# MR Moqui stack: business level (authz) security review

Date: 2026-12-18. Read-only review of fresh clones. Nothing was pushed, committed or changed in any repository.
The review itself ran only read-only scan scripts (in `scan/` and `parts/scripts/`) and the two patch scripts (in
`patches/`), which work on a scratch copy.

**Updated the same day, after David read the first version.** He asked for the two patch files to be tested on a
build and answered the nine decisions. mr-moqui was built in a scratch copy and the patches were tested there on a
running server: section "Patches" and [patches/test/test-results.md](patches/test/test-results.md). His nine
answers and what each calls for are in section "Decisions". Three of the answers did not fit the code cleanly (F1 to
F3). He settled those too, between 17:38 and 18:10 UTC, and the section gives those three follow-up answers first.
Nothing the decisions call for has been built.

| Repository | Commit reviewed | Role in this review |
|---|---|---|
| mr-moqui | `5f70fc83f8dbd154c068b6830663cc304d5f3da9` (2026-12-18 06:55 -0600) | authz engine, filter engine, framework permissions and seed |
| mr-mantle | `ed780ea` | data model, views, services, organization filter rows, 222 permissions |
| mr-marble | `e1c01c9` | ERP screens, the `MARBLE_USER_ORG` set |
| mr-boss | `bd56c8b` | BOSS apps, area groups, capability registry, 13 permissions |
| mr-pass | `78c90eb` | public apps (no security seed rows, no entity finds) |
| mr-finance, mr-map, mr-phone, mr-keyboard | `87c66ee`, `3948592`, `eb06890`, `6347003` | add-on apps, scanned |
| mr-l10n, mr-home, mr-three | `c0efb0a`, `0ce3257`, `4c67223` | scanned, nothing found that bears on authz |

All clones were fetched on 2026-12-18 at about 13:36 UTC. mr-code (`3e766ed4`) and mr-gpl-helper (`73d3db2`) were
looked at and are not components of the stack.

David's ask (Dec 18): a business level (authz) security review. Look for permissions that could be implemented as
authz, authz plus existing org filters, or authz plus new authz entity filters. Update view-entities used in finds
as needed to include paths back to the internal org for the existing org authz entity filters, and the same for any
other filters. Latest code in mr-moqui and each add-on repo, results in a report to download, like before.

## Result in short

1. **All 317 permissions are classified.** 43 could be authz alone (A), 66 authz plus the existing organization
   filters (B), 14 authz plus a new entity filter (C), 118 must stay permissions (D) and 76 are mixed (E): some
   sites could move, some cannot. The full table is in [permissions-by-class.md](permissions-by-class.md).
2. **One thing stands in front of most of the B and C moves.** Mantle and BOSS script services read with
   authorization off (`ScriptLib.js:129`, `:232`), so no entity filter applies on those paths and the organization
   rule is written in code. About 13,500 of the 20,900 find sites in the stack run with authz off. A permission can
   only become "authz plus filters" where the finds behind it run with authz on. Finding R1.
3. **The 43 class A permissions do not have that problem** and are the cheap moves. Most of them already have a
   parallel artifact group that is kept in step by hand (Insights, Commerce, Marketing, Sales settings, the People
   kiosk). Finding M1.
4. **54 view-entities do not carry the fields the existing filters compare.** 32 need only alias lines and 22 need a
   decision. Three of them change what users see today: two lists on the Marble Shipping dashboard come out empty,
   the BOSS Create Picklists search is refused, and the CalcGrid sales sheet is refused. Findings W1 to W3.
5. **Two patch files for mr-mantle are beside this report**: 20 alias lines in the 10 views that are found with
   authz on today, and 32 alias lines in 21 views nothing finds yet. Both apply cleanly to `ed780ea`, were
   checked with the scan's model of the filter engine, and were then **tested on a running server**: a new test of
   all 31 views fails 4 of its 5 checks on the unpatched views and passes all 5 with both patches. The existing tests of mr-mantle, mr-marble and mr-boss give the same result with both patches as with none: the same 22 checks and one spec setup fail either way, and none fails only with the patches.
   Section "Patches".
6. **Six groups of entities and views are found with authz on and no filter reaches them.** Three places read a
   record by an id from the request with nothing else limiting it: expired contact info of any party, any GL
   journal, and any payment method on the Bank Files screen. Findings U1 to U6.
7. **The nine decisions are answered** (Dec 18): filters become the rule, view-only rows for read-only groups, the
   mr-boss form for the all-organizations switches, admin rows unfiltered with no active organization, the
   ancestor rule for Facility, `filter-through` per view, an Asset and a Request row, patch 02 applied, and a guard
   on authz writes. Three did not fit the code cleanly, and David settled them the same day (F1 to F3 in section
   "Decisions"): an area admin sees every organization and the all-organizations permissions are dropped; picking
   an organization you do not belong to counts only in areas where you are an admin; and Facility gets the plain
   ancestor rule in the stock apps and a third-party term in the other apps. He confirmed at 18:10 UTC that F1
   covers all twelve permissions of that form, not only the five the question named.

## How to read this

- Finding ids in this report: `R` what stands in the way, `M` permission moves, `W` view-entities, `U` entities and
  views no filter reaches, `X` other things found on the way. Each one names the part findings it is built from.
- Part files hold the evidence (file:line), the rule as it is in code today, the authz form it could take, what
  could go wrong and how to test:
  - `P1-*`: [parts/P1-framework.md](parts/P1-framework.md), the 82 framework permissions.
  - `P2-*`: [parts/P2-money.md](parts/P2-money.md), accounting, ledger, invoices, payments (31).
  - `P3-*`: [parts/P3-make-and-stock.md](parts/P3-make-and-stock.md), facility, inventory, manufacturing,
    maintenance, quality (47).
  - `P4-*`: [parts/P4-buy-sell-goods.md](parts/P4-buy-sell-goods.md), purchasing, orders, returns, shipping,
    catalog, prices (37).
  - `P5-*`: [parts/P5-customer.md](parts/P5-customer.md), sales, support, commerce, marketing, contacts (64).
  - `P6-*`: [parts/P6-people-projects-boss.md](parts/P6-people-projects-boss.md), people, payroll, projects,
    Insights and the mr-boss permissions (56).
  - `V1-*`: [parts/V1-flagged-views.md](parts/V1-flagged-views.md), every view the scan flagged against a filter set,
    with the line to add or the decision needed.
  - `V2-*`: [parts/V2-unreached.md](parts/V2-unreached.md), entities and views no filter reaches, with an inventory
    of all 20,943 find sites.
- Classes: **A** authz alone. **B** authz plus the existing organization filter sets. **C** authz plus a new entity
  filter. **D** stays a permission. **E** mixed.
- Effort: **S** a day or less, **M** up to about a week, **L** more than that or it touches many files.
- Raw counts and every view against every filter are in [scan/authz-scan.md](scan/authz-scan.md).

### What was read, built or run

- **Run:** `scan/scan.py` (mine), the scripts in `parts/scripts/`, and `patches/make_patch.py` and
  `patches/check_patch.py`. All read the clones only. The patch scripts write to a scratch copy of mr-mantle.
- **Not run in the review:** no build, no server, no test suite. Every statement about behavior below is from
  reading code and seed data, except what the next point covers.
- **Built and run afterwards, on David's word (Dec 18):** `./moq build --no-gpl-helper` of mr-moqui `5f70fc8` with
  mr-mantle, mr-marble, mr-boss and mr-pass in a scratch copy, and `./moq test` there with an embedded PostgreSQL
  and the full seed and demo data. A new test, `patches/test/ViewFilterAliases.spec.js`, ran three times: unpatched,
  with patch 01, with both. It reproduced W1 (the reserved list on the Marble Shipping dashboard is empty for a
  user whose organization has a reservation) and the refusals behind W3 and W8 under a BOSS area, and showed each gone
  with the patches. W2 is a decision view with no patch and was not run. The existing regression specs of mr-mantle, mr-marble and mr-boss (850 specs, 5,739 features, `./moq test mr-mantle mr-marble mr-boss --db snapshot --workers 4`) were then run twice, with both patches and with none: 5,563 features pass with the patches, and the 22 features and one spec setup that fail are the same ones that fail unpatched ([patches/test/suite-comparison.md](patches/test/suite-comparison.md)). Acceptance specs were not run.
- **Read:** eight agents worked from one brief ([parts/BRIEF-common.md](parts/BRIEF-common.md)); each part lists
  what it opened and ends with a "Not checked" section. I read these myself after the parts came back:
  `ScriptLib.js:129,232`, `EntityLib.js:1-8`, `filter.rs` `map_conditions`, the view, filter map and finds behind
  W1, the find behind W2, the screens behind U1, U3 and U5, the `BOSS_PUR_LISTS` rows behind R2, the framework
  `ALL_USERS` row behind R3, and `ProjectServices.xml:4018` behind X3.
- **Scan limits** (from the two view parts, which checked the scan against the engine): the label "narrower" hides
  the case where a filter collapses to `key IS NULL`; one pair is labelled narrower and is wider
  (StoreReturnItemView on ReturnHeader); "views no filter reaches" is 65, not 72; and section 4 of the scan leaves
  out WorkEffort, Request and RateAmount because one set (`BOSS_PROJECT_CLIENT`) names them.

### Totals

| | Count |
|---|---|
| Permissions | 317 (222 mr-mantle, 82 mr-moqui, 13 mr-boss); 34 of the 82 framework ones are sealed |
| Code sites that read a permission | 3,148 |
| User groups, capability bundles | 180, 159 |
| Artifact groups, ArtifactAuthz rows | 353, 870 (476 rows carry a filter set) |
| Entity filter sets, entity filters | 8, 513 |
| Entities, view-entities | 1,493, 455 |
| Find sites | 20,943: 6,598 with authz on (4,665 on business entities, 467 distinct entities and views), 13,508 with authz off (11,035 through helper libraries), about 840 the scripts could not tell (helper not traced, dynamic entity name, relationship read) |

| Part | A | B | C | D | E | Total |
|---|---|---|---|---|---|---|
| P1 framework | 6 | 0 | 0 | 60 | 16 | 82 |
| P2 money | 0 | 8 | 0 | 13 | 10 | 31 |
| P3 make and stock | 0 | 20 | 2 | 6 | 19 | 47 |
| P4 buy, sell, goods | 1 | 11 | 2 | 14 | 9 | 37 |
| P5 customer | 26 | 10 | 4 | 11 | 13 | 64 |
| P6 people, projects, BOSS | 10 | 17 | 6 | 14 | 9 | 56 |
| **All** | **43** | **66** | **14** | **118** | **76** | **317** |

## How the pieces behave (what the findings rest on)

Read from `mr-moqui/crates/moqui-core/src/user/authz.rs` and `filter.rs`.

- **Authz decision** (`authz.rs:621`). An inheritable ALLOW on the frame below covers a new frame. A DENY for one
  of the user's groups stops a plain ALLOW, also an inherited one. ALWAYS skips every check, also a DENY
  (`:664-671`). A member `filterMap` must equal the call's parameters and passes when there are none (`:813-818`).
  Nothing is checked while authz is disabled.
- **The pattern already in use for an area inside an app**: DENY to the launcher group plus ALWAYS to the role
  groups, for example `mr-boss/data/BossSetupPeopleReportData.xml:109-133`.
- **Entity filters** apply only with authz on, only to entities outside `moqui.*`, and only when the authz record
  that authorized the top frame carries filter sets. A filter reaches a view only through a **direct member**. The
  condition is put on the view's alias of the member's field. When the alias is missing, the term is dropped if the
  set has `allowMissingAlias="Y"`, and otherwise the whole find becomes `1 = 0`.
- **Under allow-missing, each branch of an OR is judged alone.** A map like
  `{_join:'or', _list:[{organizationPartyId}, {buyerOrganizationPartyId}, {orderItemSeqId:null}]}` on a view that
  aliases only the key collapses to `orderItemSeqId IS NULL` (`filter.rs:445-510`). That is how a filter meant to
  keep rows turns into one that drops all of them (W1).
- **No filter can join to a parent.** Child rows rely on scope columns added by extend-entity and kept by EECA
  triggers, on a context list of parent keys (such as `filterFacilityIds`), or on a view that has the parent as a
  direct member. A member can also be marked `filter-through` another required member.
- **The eight filter sets**:

| Set | On missing alias | Carried by | Notes |
|---|---|---|---|
| `MANTLE_USER_ORG` | refuses (`1 = 0`) | BOSS launcher and role rows | the main organization set |
| `MANTLE_ACTIVE_ORG` | drops the term | ADMIN and app admin rows | applies only while an active organization is chosen |
| `MARBLE_USER_ORG` | drops the term | Marble groups | holds the only Asset filter row |
| `MANTLE_PRIVATE_CONTACT` | | beside the organization sets | private contacts by owner user |
| `COMMERCE_STORE` | | BOSS Commerce rows only | 7 filters |
| `BOSS_PROJECT_CLIENT` | refuses, by design | client portal rows | context lists of project and order keys |
| `CALC_NO_PAYROLL`, `CALC_NO_MAILBOX` | refuse, by design | three CalcGrid grants | |

  The organization rows are in `mr-mantle/data/15-seed-initial/OrganizationFilters.xml`; the context
  (`filterOrgIds`, `filterFacilityIds`, `activeOrgId`) is set by `mantle.party.PartyServices.setup#UserOrganizationInfo`.

## Ranked findings

### R: what stands in the way of moving permissions to authz

| ID | Finding | Effort | Evidence | Parts |
|---|---|---|---|---|
| R1 | Script services read with authorization off, so entity filters and service authz rows never apply on those paths. The organization rule is written in code, in about ten scope libraries. | L | `mr-moqui/runtime/components/base/framework/service/org/moqui/ScriptLib.js:129` (`find` ends in `.disableAuthz()`), `:232` (`call` the same); `mr-mantle/service/mantle/ledger/EntityLib.js:1-8` ("Nothing here authorizes") | P2-01, P3-01, P4-01, P5-01, P6-01 |
| R2 | BOSS area rows give an inheritable ALWAYS for every action to every role group of the area, the read-only group included. Only the permission in code separates a reader from a buyer. A service-level authz row cannot narrow it, because ALWAYS skips every check below. | M per app | `mr-boss/data/BossSetupData05PurchasingAndCustomerService.xml:42-63` (`BOSS_PUR_LISTS`: DENY launcher, then ALWAYS ALL for buyer, planner, approver, read-only and admin); `authz.rs:664-671` | P4-02, P3-02, P1-07 |
| R3 | Mantle and framework services are granted in wide groups, so the service row decides nothing: about 14 framework admin service groups are ALLOW for `ALL_USERS` with the `ADMIN_*` permission as the only gate, and every Mantle money service is in one flat group. | M | `mr-moqui/runtime/components/base/framework/data/SecurityTypeData.xml:151-155`; `mr-boss/data/BossAccountingSetupData.xml:111-217`; `mr-boss/data/BossSetupData01GroupsAndLaunchers.xml:206-209` | P1-01, P2-05, P3-02 |
| R4 | The code rule and the filter rule are not the same rule. Moving a permission to "authz plus the existing filters" changes who sees what unless these are settled first (see the table below). | M | see below | P2-02, P3-04, P4-04, P6-03, P6-04 |
| R5 | The same row rule is written three times in some areas: scope library, dataset row filter, entity filter. | M | `mr-mantle/service/mantle/sales/SalesWorkspace.js:204` | P5-16, P6-06 |
| R6 | Sealing protects permissions only. Nothing guards who writes ArtifactAuthz rows, so a rule that moves from a sealed permission to an authz row loses the seal. | L if wanted | `mr-moqui/crates/moqui-core/src/service/security_checks.rs:92-116` | P1-06 |
| R7 | The capability registry registers launcher bindings only, so a permission replaced by an area row has nowhere to be shown or granted from the registry. | M | `mr-moqui/runtime/components/base/framework/entity/SecurityEntities.xml:747` | P6-15 |

**R1 was the one to decide first. Decided on Dec 18: the second way, filters become the rule** (decision 1). The
two ways were:

1. Keep the libraries as the place where the rule lives, and treat filters as a second line for the paths that do
   run with authz on (Marble screens, REST, CalcGrid, reports). Then class B and C mean "the gate becomes an authz
   row, the row rule stays in the library". This is close to what the code does now.
2. Give `ScriptLib` an authz-on `find` and move services over area by area, so the filter rows become the rule and
   the scope libraries shrink. This is the larger change and it makes every view fix in section W matter for BOSS
   too, since today most BOSS reads never reach a filter.

**R2 had two workable forms; decided on Dec 18: the first, view-only rows** (decision 2). The forms (P4-02): give read-only groups `AUTHZA_VIEW` on the area instead of `AUTHZA_ALL`, so
that write services need a row of their own for the writer groups; or split screens by role. For the first, a
service's action comes from its verb (`mr-moqui/crates/moqui-core/src/service/call.rs:1614-1622`): `create`,
`update`, `store`, `delete`, `view`, `find`, `get` and `search` map to an action and anything else is `all`, so a
read service named `preview#` or `validate#` would be refused for a view-only group unless it declares its action.

**R4, the rule differences.** Decided on Dec 18: the first row by decision 3, the second by decision 4, the fourth by
decision 5. "Side of the book" and "Returns" were not asked and stay rules in code. See "Decisions" for what each
answer calls for. Three follow-up answers (F1 to F3) change the first, second and fourth row further: the permissions
in the first row are dropped, and Facility gets a set of its own for stock work.

| Difference | Code rule | Filter rule | Evidence |
|---|---|---|---|
| "All organizations" switches | `ACCOUNTING_`, `PEOPLE_`, `PROJECT_`, `FACILITY_`, `COMMERCE_ALL_ORGANIZATIONS` widen the code scope. Mantle reads `PEOPLE_` and `PROJECT_ALL_ORGANIZATIONS` alone at 14 sites. | `filterOrgIds` stays the user's organizations; `get#PartyOrganizationInfo` honors only `ACCOUNTING_ALL_ORGANIZATIONS`. The four mr-boss switches use "root row carries `MANTLE_ACTIVE_ORG`, plus the sealed permission". | `mr-mantle/service/mantle/party/PartyServices.xml:708-720`; `mr-boss/service/ironstone/shared/AppAccess.js:156-171` |
| Admin rows with no active organization | An `ACCOUNTING_ADMIN` holder is kept to its own organizations. | `BOSS_ACCOUNTING_ADMIN` carries only `MANTLE_ACTIVE_ORG`, which applies only while an active organization is chosen, so an authz-on find is not organization filtered. | `mr-boss/data/BossAccountingSetupData.xml:214-217`; `mr-mantle/service/mantle/account/InvoiceWorkflowLib.js:68-89` |
| Side of the book | `RECEIVABLE_*` or `PAYABLE_*` is picked by which side the internal organization is on. | The Invoice row matches from, to or override organization: both sides. Marble Find Invoice reads both sides. A `direction` filter would be new. | `InvoiceWorkflowLib.js:117-131`; `mr-marble/screen/SimpleScreens/Accounting/Invoice/FindInvoice.xml:454-463` |
| Facility owner | A facility with no owner belongs to its nearest owning ancestor (depth 12). Stock posting tests the row's own owner. | `MANTLE_USER_ORG` compares `ownerPartyId` only. `MANTLE_ACTIVE_ORG` and `MARBLE_USER_ORG` leave Facility out on purpose (third-party facilities). `filterFacilityIds` already holds the ancestor rule. | `mr-mantle/service/mantle/facility/FacilityScope.js:13-59`; `OrganizationFilters.xml:236`, `:517-519`; `PartyServices.xml:586-597` |
| Scope helpers | Four organization scope helpers in buy and sell, three different every-organization switches. | one context value | `FacilityScope.js:13`; `mr-mantle/service/mantle/order/ReturnPolicies.js:99` |
| Returns | permission chosen by the return's side and status | the ReturnHeader row is wider for intercompany returns | `mr-mantle/service/mantle/order/ReturnHeaders.js:35` |

### M: permissions that could move, cheapest first

| ID | Move | Class | Permissions | Effort | Evidence | Parts |
|---|---|---|---|---|---|---|
| M1 | Drop gates that only repeat an artifact group that already exists, and let the capability or menu flag ask the area grant (as `AppAccess.js` `areaGrant` does, `:109-114`). | A | 9 `INSIGHTS_*` (parallel groups kept in step by hand in files 07, 09, 12); `PEOPLE_KIOSK_PUNCH` (doubles `BOSS_PPL_KIOSK`); `SALES_CONFIGURE`, `MARKETING_CONFIGURE`, `COMMERCE_ORDER_VIEW` (doubled by `BOSS_SAL_SETTINGS`, `BOSS_MKT_SETTINGS`, `BOSS_COM_ORDERS`); menu and button reads | S to M | `mr-boss/service/ironstone/insights/Insights.js:85-87` against `mr-boss/data/BossSetupData07InsightsAndAdminAccess.xml:95-130`; `mr-boss/data/BossSetupData15PeopleTimeAndPayroll.xml:374`; `mr-boss/screen/Sales.xml:91` | P6-12, P6-13, P6-17, P5-14 |
| M2 | Whole-service gates in Commerce, Marketing, Sales and Support: one artifact group per permission over the services it guards, DENY for the launcher group and ALWAYS for the role groups. BOSS has one user group per permission here, so the rows map one to one. | A | the other 23 class A permissions of P5 (for example `COMMERCE_STORE_EDIT`, `COMMERCE_THEME_PUBLISH`, `MARKETING_AUDIENCE_EXPORT`, `SALES_QUOTE_EDIT`, `SUPPORT_KNOWLEDGE_EDIT`), `SHIPPING_CARRIER_EDIT`, `EVIDENCE_VERIFY` | M | `mr-mantle/service/mantle/product/StoreAdmin.js:134-136`; `mr-mantle/service/mantle/shipment/carrier/CarrierSetupServices.xml:42` | P5-09, P5-17, P4-13 |
| M3 | Framework pilots: three admin permissions that only gate whole services, and three owner-change permissions that are "own, or permission, on a parameter" and could be a member `filterMap`. | A | `ADMIN_AUDIT_VIEW`, `ADMIN_BACKUP_VIEW`, `ADMIN_BACKUP_RUN`; `DRIVE_`, `EMAIL_ACCOUNT_`, `REPORT_OWNER_CHANGE` | M | `mr-moqui/runtime/components/base/framework/service/org/moqui/admin/Audit.js:66-68`; `.../resource/FileServices.xml:492-493` | P1-02, P1-03 |
| M4 | `PROJECT_MANAGE` pure gates: add three services and two ProjectDetail transitions to `BOSS_PROJECTS_MANAGERS`, whose DENY rows are already there. Today the ProjectDetail screen is open to the team and only the code check stops Clone and Save as template. | A (gate sites) | `PROJECT_MANAGE` | M | `mr-boss/screen/Projects/Projects/ProjectDetail.xml:110,120`; `mr-boss/data/BossSetupData02Projects.xml:217-230` | P6-08 |
| M5 | Settings and setup gates that pair "may edit" with "an organization from the request": authz row plus the organization sets, once the service's reads run with authz on. Small ones first. | B | `EVIDENCE_ADMIN`, `PARTY_LOCATION_EDIT`, `RESOURCE_POLICY_VIEW`, `RESOURCE_POLICY_EDIT`, purchase and customer service policy settings, `ADMIN_SETTINGS_MANAGE` (repeats the organization test by hand in two places) | S each | `mr-mantle/service/mantle/record/Evidence.js:57`; `mr-boss/data/BossSetupData05PurchasingAndCustomerService.xml:101`; `mr-mantle/service/mantle/party/Identity.js:94-120` | P6-16, P4-12, P1-05 |
| M6 | Make and stock: the gates are uniform first-step checks and the row rule is the organization or the facility. 20 class B permissions. Needs R1 and the Facility decision in R4. | B | facility, inventory, production, maintenance and quality view and edit permissions | L | `mr-boss/data/BossSetupData01GroupsAndLaunchers.xml:206-209`; `PartyServices.xml:586-597` | P3-02 to P3-08 |
| M7 | Money: 8 class B permissions, after R1, R3 and the first three rows of R4. | B | accounting view, settings and period permissions | L | `InvoiceWorkflowLib.js:68-89` | P2-01 to P2-06 |
| M8 | Buy and sell: catalog ladder (same rule as the Product filter row, BOSS Products groups already double it), purchase order writes, shipment work. After R1 and R2. | B | 11 class B permissions of P4 | M to L | `mr-mantle/service/mantle/product/CatalogPolicy.js:16`; `mr-mantle/service/mantle/order/PurchaseOrders.js:70-111` | P4-03, P4-06, P4-10 |
| M9 | Customer and people rows by organization: Request and support configuration, marketing rows, message templates and sending profiles, the People "staff" rule, the `*_ALL_ORGANIZATIONS` switches as "active-organization row plus sealed permission". | B | 10 of P5, 17 of P6 | M each | `mr-marble/screen/SimpleScreens/Request/FindRequest.xml:209-219`; `mr-mantle/service/mantle/marketing/MarketingAccess.js:85`; `mr-mantle/service/mantle/humanres/People.js:290-354` | P5-05, P5-10, P5-11, P6-01 to P6-04 |
| M10 | New filters with context lists, in the way `BOSS_PROJECT_CLIENT` already works. | C | `MAINTENANCE_ASSIGNED_VIEW` (`assignedWorkIds` on WorkEffort), `MAINTENANCE_REQUEST_VIEW_OWN` (`filedByPartyId`), Sales own or team (`SALES_TEAM_VIEW`), sales forecasts (`internalPartyId`), staff project visibility, `RESOURCE_BOOKING_VIEW_ASSIGNED`, the payroll origin rule (`CALC_NO_PAYROLL` exists and is bound to only 3 CalcGrid grants), price edit by row direction, `COMMERCE_STORE` rows for about 40 more store keyed entities | M to L each | `mr-mantle/service/mantle/sales/SalesAccess.js:240-257`, `:765`; `mr-mantle/service/mantle/work/ProjectServices.xml:515`; `mr-mantle/data/10-seed/Accounting.xml:314-317`; `mr-mantle/service/mantle/product/PricePolicy.js:94-110`; `mr-boss/data/BossSetupData06CommerceAndAdmin.xml:239` | P3-09, P3-10, P5-02, P5-03, P5-08, P6-06, P6-07, P4-05 |

**What stays a permission (118 class D), and why.** These decide by something an authz row cannot see: the status
or the amount of the record (approvals, hold release, `FISCAL_REOPEN` at `LedgerServices.xml:1784-1787`,
`GL_POST_CLOSED`); whose record it is (owner change, note admin, another user's calendar); a field level
(`PAYMENT_NUMBER_VIEW`, `TIME_ENTRY_RATE`, cost fields); segregation of duties (`*_SELF_APPROVAL`); a kind of user
(`PROJECT_CLIENT` at 84 sites, `EXTERNAL_USER`); holder lists (about a dozen sites look up who holds a permission
to pick approvers); and the sealed framework permissions that the grant guard and the narrow credential rule read.
P1-07 adds one structural reason: under the System and Tools roots ADMIN holds an inheritable ALWAYS, so only a
permission can narrow an ADMIN member there.

### W: view-entities and the existing filters

54 views were flagged against the three organization sets and `COMMERCE_STORE` (134 view and filter pairs). Every
definition was opened. 32 need only alias lines; 22 need a decision. Only 26 of the 54 are named anywhere outside
the entity files. Ranked by how much the view is found with authz on. "U" is `MANTLE_USER_ORG` (refuses), "A" is
`MANTLE_ACTIVE_ORG` and "M" is `MARBLE_USER_ORG` (both drop the term).

| ID | View (defined at) | Today | Found with authz on by | Needs | In patch |
|---|---|---|---|---|---|
| W1 | `mantle.facility.FacilityShippingReservationSummary` (`mr-mantle/entity/facility/FacilityViews.xml:244`) | U refused. A and M: the OrderItem filter collapses to `orderItemSeqId IS NULL` on an inner-joined member, so **zero rows**. M: Asset unfiltered. | Marble Shipping dashboard, both reservation lists (`mr-marble/screen/SimpleScreens/Shipping/dashboard.xml:27,32`) | OITM `organizationPartyId`, `buyerOrganizationPartyId`; AST `ownerPartyId`, `facilityId` | 01 |
| W2 | `mantle.order.OrderPartFindView` (`mr-mantle/entity/order/OrderViews.xml:86`) | U refused on PROD (Product, optional member at `:121`). A and M: Product term dropped. | BOSS Create Picklists preview and create (`mr-mantle/service/mantle/work/ShipmentWorkServices.xml:414,326`); Marble Find Order, order queues | `filter-through="OPRT"` on PROD. **Decided: yes** (decision 6) | no |
| W3 | `mantle.order.OrderItemAndPartSummary` (`OrderViews.xml:409`) | U refused on OHDR. A and M: OrderHeader term dropped (part and item still filtered). | CalcGrid sales profile under BOSS (`mr-mantle/data/10-seed/Sales.xml:29`); Marble Edit Promotion, Order Item Summary report | OHDR `organizationPartyId`, `buyerOrganizationPartyId`, `orderId` | 01 |
| W4 | `mantle.shipment.ShipmentFindView` (`mr-mantle/entity/shipment/ShipmentAndCarrierViews.xml:34`) | U refused on SHIS, OHDR, SPRS. A and M: those three unfiltered (SHMT filtered). | Marble Find Shipment, Picklist Detail, Add Shipment, shipment queues | `filter-through="SHMT"` on three members (needs W11). **Decided: yes** | no |
| W5 | `mantle.product.asset.AssetFindView` (`mr-mantle/entity/product/AssetViews.xml:171`) | U refused on AOITM. A and M: OrderItem term dropped. | Marble Find Asset and product transitions | `filter-through="AST"` on AOITM. **Decided**; under BOSS rows it works only once Asset has a row in `MANTLE_USER_ORG` (decision 7) | no |
| W6 | `marble.order.OrderItemReceiving` (`mr-marble/entity/MarbleOrderViews.xml:64`) | U refused on PRD. A and M: Product term dropped. | Marble Purchases to Receive, shipment queues | `filter-through="OITM"` on PRD. **Decided: yes** | no |
| W7 | `mantle.order.return.ReturnHeaderDetail` (`mr-mantle/entity/order/ReturnViews.xml:20`) | U refused on RITM and OHDR. A and M: both unfiltered (RTNH filtered). | Marble Find Return, two finds | `filter-through="RTNH"` (needs W11). **Decided** | no |
| W8 | Seven more views found with authz on that need only aliases: `ShipmentItemSourceOrderItem`, `AssetIssuanceLotSummary`, `FacilityShippingSummary`, `ReturnItemQuantity`, `AcctgTransEntryReceiptSummary`, `CarrierShipmentMethodDetail`, `AssetAndProduct`, and `AssetPoolStoreDetail` for `COMMERCE_STORE` | U refused, A and M term dropped or narrower | Marble shipment, order, asset and store screens (V1-08 to V1-11, V1-13 to V1-15, V1-17) | one to three aliases each, listed in "Patches" | 01 |
| W9 | `mantle.party.FindPartyView`, `mantle.product.asset.ContainerAndAsset` | M: an optional Asset member is unfiltered | Marble Customer Data, Find Container | `filter-through` for FindPartyView (through Party). ContainerAndAsset has no filtered required member to go through: not settled (decision 6). Both become refusals under BOSS rows once decision 7's Asset row is in | no |
| W10 | 37 flagged views nothing finds with authz on: 21 need only aliases, 16 need a decision (optional members, the same entity joined twice, aggregates) | U refused, A and M unfiltered or narrower | none found (V1-18 to V1-28) | aliases for 21 (**decided: apply**, decision 8); the rest get `filter-through` when first used (decision 6) | 02 (21 views) |
| W11 | Schema gap: the parser reads `filter-through` on `member-relationship` (`mr-moqui/crates/moqui-db/src/model/view.rs:279`), the XSD declares it only on `member-entity` (`mr-moqui/runtime/components/base/framework/xsd/mr-entity-definition.xsd:529-538`) | W4 and W7 would fail XSD validation as written | | add the attribute to the XSD, a few lines in mr-moqui. **Decided: yes**, with decision 6 | no |

Notes on this table:

- **W1, W2 and W3 are behavior today, not only hardening.** W1 and W2 I traced through the view, the filter map
  (`ZmeMarbleErpSetupGroupsData.xml:184-185` for W1), the find and `map_conditions`. W1 and W3 were then reproduced
  on a running server and are gone with patch 01 (section "Patches"). W2 is still read from code only.
- **Adding an alias makes a filter start to apply.** Where a term is dropped today (sets A and M), users of those
  screens will see fewer rows after the patch: rows that belong to another organization. That is the intent of the
  filter, and it is still a visible change. The three Facility aliases in patch 02 hide rows whose facility belongs
  to another organization, because the Facility map has no `_NA_` branch (`OrganizationFilters.xml:236`).
- **Nuances the view part found in the engine**: `1 = 0` arises only when no member of that entity has the alias,
  so with the same entity joined twice and one aliased, the other is left unfiltered. For a `join-optional` member
  the condition lands in WHERE, so rows without the member are dropped unless the map has a null-primary-key branch
  and the view aliases that key.
- **Optional members: decided on Dec 18, `filter-through` per view** (decision 6). The other way, a
  null-primary-key branch in the Party, Product and Facility maps so that an optional member can simply be aliased,
  was not chosen.
- `BOSS_PROJECT_CLIENT`, `CALC_NO_PAYROLL` and `CALC_NO_MAILBOX` refuse on purpose
  (`mr-boss/data/BossSetupData02Projects.xml:17-21`, `mr-mantle/data/10-seed/Accounting.xml:314-317`,
  `mr-mantle/data/10-seed/MarketingAndCommerce.xml:348-350`). Their refusals are left alone.
- The full list, one row per view with the exact line to add, is the Inventory table in
  [parts/V1-flagged-views.md](parts/V1-flagged-views.md) (from line 415).

### U: entities and views no filter reaches, found with authz on

| ID | What | Found with authz on | Limited today by | Proposed | Effort |
|---|---|---|---|---|---|
| U1 | `PartyContactMechInfo`, `PartyContactMechTelecomNumber`, `PartyContactMechPostalAddress`: the members are PartyContactMech and ContactMech only, no Party, so neither the Party organization rows nor `MANTLE_PRIVATE_CONTACT` reaches them | 71 sites. `mr-marble/screen/SimpleScreens/Party/EditParty/ExpiredContactOther.xml:16-26` is `standalone="true"` and finds by a `partyId` from the request | EditParty reads the parent through a filtered view first. ExpiredContactOther: nothing | Add a Party member keyed `partyId` to the three views, with aliases of `ownerPartyId` and `privateOwnerUserId`. No new filter row | M |
| U2 | `mantle.product.asset.Asset` has a filter row only in `MARBLE_USER_ORG` | 118 sites, for example `mr-mantle/service/mantle/product/AssetServices.xml:35` | Marble: the row at `ZmeMarbleErpSetupGroupsData.xml:298-299`. In a BOSS frame: nothing, or a hand-written owner condition | The same row in `MANTLE_USER_ORG`, after five views get their Asset aliases (it refuses on a missing alias). **Decided: add** (decision 7) | M |
| U3 | Ledger organization rows: `GlJournal`, `GlAccountOrgTimePeriod`, `GlAccountOrganization`, `PartyAcctgPreference`, `JournalPreview`, `AccountingCloseRun`, `StatementImport`, and the ledger config mapping entities with their 8 views | `mr-marble/screen/SimpleScreens/Accounting/FindJournal.xml:75-76` lists `GlJournal` with only the search form inputs | FindJournal: nothing. OrgSettings tabs: a code check | About 20 plain `organizationPartyId` rows in the three sets; entities that hold the template organization need `DefaultSettings` in the list | M |
| U4 | `FacilityLocation` and the views `FacilityBoxTypeDetail`, `ProductFacilityLocationDetail`, `FacilityContactMechInfo` | 40 sites, for example `mr-marble/screen/SimpleScreens/Facility/EditFacilityLocations.xml:49-52` | parent read first plus a code check; a find by key in Select Asset has nothing | `MANTLE_USER_ORG` row on `facilityId` in `filterFacilityIds`. **Decided: yes** (decision 5) | S |
| U5 | `PaymentMethod` and the views `PaymentMethodDetail`, `PaymentMethodAndType` | 43 sites. `mr-marble/screen/SimpleScreens/Accounting/Payment/BankFiles.xml:50-53` reads a payment method by `paymentMethodId` from the request | BankFiles: nothing (the owner lookup after it does not gate) | Not a plain owner row, which would hide customer methods. Add a Party member keyed to `ownerPartyId` in the two views and move the finds by id to the view | M |
| U6 | `Request` has `organizationPartyId` (kept by trigger) and no organization filter row; the same for `WorkEffort`, `TimeEntry`, `RateAmount` | Marble Find Request reads `RequestAndParty` with authz on (`mr-marble/screen/SimpleScreens/Request/FindRequest.xml:209-219`); WorkEffort 373 sites | Request: nothing in Marble. WorkEffort: a code rule by design (`mr-mantle/service/mantle/work/ProjectServices.xml:443-449` says no entity filter covers these) | Request: an organization row (**decided: add**, decision 7). WorkEffort: leave, or a row with a `memberProjectIds` context list (a plain row would hide projects of another organization the user holds a role on, and it would reach Projects and Maintenance alike, P3-16) | M |
| U7 | 13 money entities and about 46 `mantle.humanres` entities carry `organizationPartyId` and have no filter row | mostly read with authz off | the scope libraries | with decision 1 these rows are needed before Accounting and People move to authz-on finds | M |
| U8 | `COMMERCE_STORE` has 7 rows and is bound to BOSS only; about 40 entities with `productStoreId` have none. Marble store screens read store children with authz on | `mr-marble/screen/SimpleScreens/ProductStore/EditProductStore.xml:443`, `mr-marble/screen/SimpleScreens/ProductStore/Promotion/EditPromotion.xml:59` | the parent store read | rows for the children that are found with authz on; decide whether Marble groups carry the set | M |
| U9 | Lower: Party detail entities found alone (PartyRole, Organization, Person), ledger and shipment children found alone, 60 nested view members, HR reads in place, owner-by-party configuration entities, ProductPriceList options | V2-07 to V2-13 | parent reads and code checks | per item in the part file | S to M |
| U10 | REST: 28 of 145 entity read operations in `mantle.rest.xml` name an entity or view no filter reaches | `mr-mantle/service/mantle.rest.xml:78,97,109,244,300,813,1138` | `/mantle` is granted to ADMIN only (`mr-mantle/data/15-seed-initial/Access.xml:5-8`) | nothing now; settle before any non-admin grant of `/mantle` | none |
| U11 | The scan's section 6.1: 20 allow rows over business artifacts carry no filter set at all (5 Mantle `ALL_USERS` service groups, the My Account rows, Maps, MR Phone) | finds under those rows are not filtered | code in the services | decide per row; My Account reads the user's own records by code | S each |

### X: other things found on the way

| ID | Finding | Evidence | Parts |
|---|---|---|---|
| X1 | `CARD_NUMBER_EDIT` has no server check. Its only two sites are conditions on form fields. It shows an input; no service asks for it. | `mr-marble/template/party/PartyForms.xml:480,488`; no hit in any service (grep of the stack) | P2-12 |
| X2 | `CALC_NO_PAYROLL` is bound to only three CalcGrid grants, and the same rule is written again as code in finance services. | `mr-mantle/data/10-seed/Accounting.xml:314`; `mr-mantle/service/mantle/account/InvoiceWorkflowLib.js:95` | P2-13, P6-06 |
| X3 | One `MILESTONE_APPROVE` site passes on the permission alone, where its two siblings also require the project to be visible. `get#ProjectEstimate` runs first and may refuse; that service was not opened. | `mr-mantle/service/mantle/work/ProjectServices.xml:4018` against `:3572`, `:4348` | P6-18 |
| X4 | A group name is checked in code beside a permission. | `mr-boss/service/ironstone/projects/ProjectRequestServices.xml:60` | P6-14 |
| X5 | Framework ties of permission to artifact are loose: the screen `permission` attribute is display only, `StatusFlowTransition.userPermissionId` is read by the engine and no seed row sets it, and eleven registry fields hold permission ids as data. | `mr-moqui/crates/moqui-core/src/service/status_check.rs:79-87` | P1-08 |
| X6 | Housekeeping: permissions with no grant or no site (`DEV_AIDE_VIEW` has no grant), every VIEW and MANAGE pair granted to the same groups in all seed data, one gate whose holders differ from its area's authz. | `mr-boss/screen/Admin/Agents/AgentsHome.xml:82`; `mr-boss/data/BossSetupData08CapabilityRegistry.xml:512-526` | P1-09, P1-11, P1-12 |
| X7 | `SSH_GIT` is written per group by an app service with authorization off. | `mr-boss/service/ironstone/projects/CodeServices.xml:1192-1201` | P1-13 |
| X8 | Customer Service Settings in BOSS is open to more groups than the permission that guards its services. | `mr-boss/data/BossSetupData05PurchasingAndCustomerService.xml:101` | P4-12 |
| X9 | Case visibility (queue, team, assignee) is decided only in BOSS; Mantle checks organization and "mine". | `mr-boss/service/ironstone/customerservice/CustomerService.js:122-146` | P5-06 |
| X10 | The `EXTERNAL_USER` audience rule is repeated by hand in Marble where the `BOSS_PROJECT_CLIENT` filters already cover it. | `mr-marble/screen/SimpleScreens/Request/EditRequest.xml:117,377` | P1-04 |

## Decisions (answered Dec 18)

David answered all nine on 2026-12-18, between 14:38 and 14:46 UTC. Three answers did not fit the code cleanly (F1
to F3). He settled those the same day, between 17:38 and 18:10 UTC. Each entry gives the answer, what it calls for
in code and seed data, and how it sits with the code as read. **None of it is built.** The only thing run after the
answers is the test of the two patch files (section "Patches").

The three follow-up answers come first, because they change what decisions 3, 4, 5 and 9 call for.

### The three follow-up answers (F1 to F3)

Counts in this part come from [scan/authz-scan.json](scan/authz-scan.json) (870 authz rows) and from the code at
the commits in the table at the top.

**F1. An area admin with no active organization: admins see every organization.** David: "Admins see every
organization" (17:38 UTC). The option he picked read: every area admin sees all organizations, and the five
permissions are dropped.

- The problem it settles. In the mr-boss form (decision 3) "every organization" was two things: a root row that
  carries only `MANTLE_ACTIVE_ORG`, and a sealed permission tested in code
  (`mr-boss/service/ironstone/purchasing/Purchasing.js:113`, `commerce/Commerce.js:82`,
  `shared/AppAccess.js:153-171`). The filter engine knows only the first half. A row that carries only
  `MANTLE_ACTIVE_ORG` is not organization filtered while no organization is active, whoever holds it, and decision 4
  keeps that. So once an area's finds run with authz on (decision 1), every admin of the area sees every
  organization's rows until they pick one, with or without the permission.
- What the answer says. The row is the whole rule. A user who holds an admin row of an area works in every
  organization there: all of them while none is active, the active one once chosen. The permission half goes.
- What an admin row is, in the seed data: a row that carries `MANTLE_ACTIVE_ORG` and no user-organization set.
  134 of the 870 authz rows are of that kind. `ADMIN` holds 32 (28 in mr-boss, 2 in mr-mantle, 2 in mr-marble). The
  other 102 belong to 16 BOSS app admin groups: Accounting 20, Admin 11, Purchasing 11, Manufacturing 10, Customer
  Service 9, Products 9, Warehouse 8, Commerce 7, Sales 6, Marketing 3, Maintenance 2, Insights 2, Commons 1,
  Comms 1, People 1, Projects 1. 47 more rows carry `MANTLE_ACTIVE_ORG` together with a user-organization set:
  9 CalcGrid profile rows of Sales, Marketing and Accounting in mr-boss (with `MANTLE_USER_ORG`) and 38 rows of
  the Marble groups (with `MARBLE_USER_ORG`). They stay kept to the user's organizations and are not admin rows.
- **All twelve, confirmed.** The question named the five permissions the review had found the filter rule not
  honoring (`ACCOUNTING_`, `PEOPLE_`, `PROJECT_`, `FACILITY_`, `COMMERCE_ALL_ORGANIZATIONS`). Twelve permissions
  have that form, all sealed: those five and `ADMIN_`, `INSIGHTS_`, `MAINTENANCE_`, `MARKETING_`, `PURCHASING_`,
  `SALES_`, `SUPPORT_ALL_ORGANIZATIONS`. The other seven use the same two-part form that F1 was about. Asked
  whether his answer covers all twelve, David said: "Yes, all twelve" (18:10 UTC). So no all-organizations
  permission is left in any area.
- Who gains scope. Today `ADMIN` holds all twelve, and five BOSS admin groups hold their own area's: Commerce,
  Maintenance, Marketing, People and Sales. The other eleven app admin groups hold an admin row and no switch:
  Accounting, Admin, Purchasing, Manufacturing, Customer Service, Products, Warehouse, Insights, Commons, Comms and
  Projects. Where their area is kept to the user's organizations in code today, they gain every-organization scope
  there. Accounting is the clearest case (next point).
- **This sets aside the round 1 finding SEC-BOS-02 by decision.** That finding is why Accounting's admin is kept to
  its own organizations today: "every internal organization only with ACCOUNTING_ALL_ORGANIZATIONS, never by
  ACCOUNTING_ADMIN alone (SEC-BOS-02)" (`mr-mantle/service/mantle/account/InvoiceWorkflowLib.js:73`; the same at
  `mr-mantle/service/mantle/party/PartyServices.xml:705-706`). It calls for a dated note in the security review
  that the rule was changed on purpose, so round 2 does not report it again, and for the tests that assert the old
  rule to change with the code.
- Calls for, in code: the tests on the twelve permissions go, and so do their definitions, seals and grants. They
  are named about 160 times in the three repositories, comments included: 124 times in 55 service files of
  mr-mantle, 29 times in 14 service files of mr-boss, 4 times in three mr-boss screens, and 3 times in mr-marble,
  plus the seed data. Where a test decides scope it becomes "holds an admin row of this area"
  (`AppAccess.activeOrganizationRows` in mr-boss; mr-mantle cannot call that and needs a twin of its own).
- Some sites use a switch for more than scope, and each needs its replacement chosen, not only deleted:
  who may decide an approval they are not listed on (`mr-mantle/service/mantle/account/AccountingApprovers.js:55`,
  `InvoiceApprovals.js:293`); who manages shared pay grades and costing rates
  (`mr-mantle/service/mantle/humanres/CostingRates.js:102`); `isAdmin` in time and project services
  (`mr-mantle/service/mantle/work/TimesheetServices.xml:498` and `:1128`, `TimeServices.xml:1837`,
  `ProjectReportServices.xml:320`, `mr-boss/service/ironstone/projects/TimeServices.xml:716`); and who may edit a
  shared contact (`mr-boss/service/ironstone/commons/ContactServices.xml:84`).
- Marble. No Marble group holds an admin row except `ADMIN` (2 rows), so in Marble only `ADMIN` is an
  every-organization user after this change. That matches today, where `ADMIN` alone holds
  `ACCOUNTING_ALL_ORGANIZATIONS`.
- What it changes in the nine answers: decision 3 loses its permission half, decision 4 becomes the general rule
  for admins, and decision 9 moves up in the order, because the admin row is now the grant of every-organization
  scope and twelve sealed permissions stop protecting it.

**F2. Making active an organization you do not belong to: admin areas only.** David: "Admin areas only"
(17:55 UTC). The option he picked read: the pick counts in areas where the user is an admin. In their other areas
they keep their own organizations.

- The problem it settles. `get#PartyOrganizationInfo` runs once for the user, not per area
  (`mr-mantle/service/mantle/party/PartyServices.xml:581`, `:700-721`), and sets one `activeOrgId` and one
  `filterOrgIds`. If a user may pick an internal organization they do not belong to, `filterOrgIds` becomes that one
  organization in every area the user can open, through `MANTLE_USER_ORG`, also in areas where they are an ordinary
  user.
- Calls for, in that service: a user keeps an `activeOrgId` they do not belong to only if they hold an admin row
  somewhere and the party is an internal organization (the test on `ACCOUNTING_ALL_ORGANIZATIONS` at `:707-717`
  goes with F1). `filterOrgIds` becomes the active organization only when the user belongs to it, and stays
  `userOrgIds` otherwise. `filterFacilityIds` follows `filterOrgIds` as it does now (`:586-597`).
- Why that is enough. Which set applies comes from the row that authorizes the find. Admin rows carry
  `MANTLE_ACTIVE_ORG`, which compares `activeOrgId`, so they follow the pick. Every other row carries
  `MANTLE_USER_ORG` or `MARBLE_USER_ORG`, which compare `filterOrgIds`, so they never leave the user's own
  organizations. No per-area context value is needed.
- mr-boss already does this in code for one area: Warehouse sets aside an active organization the user does not
  belong to (`mr-boss/service/ironstone/warehouse/Warehouse.js:107-116`). That becomes the general rule, and the
  Warehouse code can go when Warehouse moves to filters (decision 1).
- To check when it is built:
  - The 47 rows that carry both an active and a user-organization set (third point under F1). With a pick outside
    the user's organizations one set asks for the picked organization and the other for the user's own, so the two
    together match nothing: such a user would see empty CalcGrid profiles in BOSS and empty lists in Marble until
    they clear the pick. To avoid that, those rows need the active organization only when the user belongs to it,
    which is a second context value and its own set, or they drop `MANTLE_ACTIVE_ORG` where `filterOrgIds` already
    narrows the same entities.
  - Code that reads `activeOrgId` directly: 32 service files (115 mentions) and 30 screen files across mr-mantle,
    mr-boss and mr-marble. Any of it that defaults a new record's organization from `activeOrgId`, or narrows a list
    by it, in an area where the user is not an admin, would use an organization the user does not belong to. Those
    places need "the active organization for this area": `activeOrgId` when the user belongs to it or holds an
    admin row of the area, else none.
  - The list of organizations offered for the pick: the user's own, plus every internal organization for a user
    with an admin row.
  - A user who is an admin in one area and an ordinary user in another, with another organization picked, sees all
    of their own organizations in the second area, not one. Today a pick among their own narrows both.

**F3. Facility in BOSS: the plain rule in the stock apps, a third-party term in the others.** David: "Third-party
term elsewhere" (18:02 UTC). The option he picked read: stock apps get the plain rule, and the other apps also see
facilities owned outside the internal organizations. That needs a new context value.

- The problem it settles. `MANTLE_USER_ORG` is not a stock set. 294 authz rows carry it without `MANTLE_ACTIVE_ORG`,
  across every BOSS app. With the plain ancestor rule in that set (decision 5 as first answered), a buyer in BOSS
  Purchasing would not see a supplier's or a third party's facility, where the same user in Marble does.
- Calls for, in seed data:
  - A new set for stock work (name to choose), with the Facility row "`facilityId` in `filterFacilityIds`" and the
    U4 rows for `FacilityLocation` and its three views. It should refuse a find on a missing alias, as
    `MANTLE_USER_ORG` does. The rows of the three stock apps that carry `MANTLE_USER_ORG` carry it as well:
    Warehouse 13, Manufacturing 20, Maintenance 16.
  - In `MANTLE_USER_ORG`, the Facility row at `mr-mantle/data/15-seed-initial/OrganizationFilters.xml:236` changes
    from `{ownerPartyId: filterOrgIds}` to: `facilityId` in `filterFacilityIds`, or the facility is not one of an
    internal organization. A stock row carries both sets, and both conditions together give the plain rule.
  - `MANTLE_ACTIVE_ORG` and `MARBLE_USER_ORG` keep no Facility row, so admins (F1) and Marble see every facility,
    as now. The commented-out row at `OrganizationFilters.xml:519-521` ("allow these for 3rd party facilities
    regardless of active org") stays out.
- The new context value. `setup#UserOrganizationInfo` (`PartyServices.xml:581-597`) would add the facilities of
  every internal organization, found by the same ancestor rule that fills `filterFacilityIds`. The third-party term
  is then "`facilityId` not in that list". The engine can express the row as it is: a filter map takes `_join` with
  `or` and a `_list` of inner maps, an inner map with a list and no operator compares with `in`, and an inner map
  can set `_comp` to `not-in` (`mr-moqui/crates/moqui-core/src/user/filter.rs:443-469`, `:543`, `:594`, `:603`). So
  the row is one map: two inner maps joined by `or`. No engine change is needed.
- Two things to state when it is built:
  - A facility with no owner of its own and no owning ancestor counts as third party under this rule, so every
    trading app sees it. Comparing owners instead ("`ownerPartyId` not in the internal organizations") is simpler
    but gets a facility wrong when the owner sits on a parent facility.
  - The list holds every internal facility and goes into each find as a list. That is fine for tens or hundreds of
    facilities. For a much larger number a sub-select would be better, and whether the engine's filter maps can
    express one was not checked.
- View work, as under decision 5: both sets compare `facilityId`, and with both patches applied 24 Facility members
  in 19 views have no `facilityId` alias of their own. 10 are required members and need one alias line each, 14 are
  optional and need `filter-through` (decision 6). The list is in
  [followup/member-aliases.md](followup/member-aliases.md).
- To test: a user with no organization has an empty `filterFacilityIds`, and an install with one internal
  organization and no facilities has an empty list for the new value. Check what the engine does with an empty
  list for `in` and for `not-in` before relying on either (the client set uses `|| ['_NA_']` for that case).
- Not asked and unchanged: the Asset row of decision 7 keeps "owner in `filterOrgIds` or facility in
  `filterFacilityIds`". So a buyer would see a third party's facility and not the assets in it, unless one of the
  user's organizations owns them.

### The nine answers

1. **Where the row rule lives (R1): filters become the rule.** David: "Filters become the rule". `ScriptLib` gets
   an authz-on `find`, services move over area by area, and the scope libraries shrink.
   - Calls for: an authz-on `find` beside `ScriptLib.js:129`; a decision for `call` at `:232` in the same change,
     since while it stays authz-off a service row gates only the outermost call; then, per area, its finds move to
     the new `find` and its library loses the rules the filters now carry.
   - Every view an area's finds read must carry the aliases first, because `MANTLE_USER_ORG` refuses a find on a
     missing alias. Section W stops being hardening for Marble and becomes the entry condition for each BOSS area.
   - The U7 rows (13 money entities, about 46 `mantle.humanres` entities) stop being a second line and are needed
     before Accounting and People move.
   - Of the R4 differences, decisions 3 to 5 with F1 to F3 settle three. "Side of the book" (receivable or payable picked by the
     side the organization is on) and "Returns" (permission by side and status) were not asked and stay rules in
     code until someone designs a filter for them. The four scope helpers fold into the one context value.
   - Test for each area: the same users, the same lists, before and after the move.
2. **Read-only groups on BOSS areas (R2): view-only rows.** David: "View-only rows". Read-only groups get
   `AUTHZA_VIEW` on the area, and write services get a row of their own for the writer groups.
   - Calls for, per area: the read-only group's row changes from `AUTHZA_ALL` to `AUTHZA_VIEW`
     (`BOSS_PUR_LISTS` at `mr-boss/data/BossSetupData05PurchasingAndCustomerService.xml:42-63` is the pattern); an
     artifact group for the area's write services, granted to the writer groups; and `authz-action="view"` on the
     read services whose verb is not one of the eight the engine maps (`call.rs:1614-1622`).
   - Size of the last part: 2,116 of 4,043 services in mr-mantle and 455 of 1,257 in mr-boss have a verb outside
     `create`, `update`, `store`, `delete`, `view`, `find`, `get`, `search`, and one of them declares an action.
     Only those a screen, a transition or REST calls directly under a BOSS area matter, since inner calls go
     through `ScriptLib` `call`. Each has to be sorted into read or write by hand.
   - Fits decision 1. The permission that divides reader from writer today can go area by area once the rows are in.
3. **The "all organizations" switches (R4): the mr-boss form for all five, then the row alone (F1).** David:
   "mr-boss form for all". As first answered: the root row carries `MANTLE_ACTIVE_ORG`, plus the sealed permission,
   for `ACCOUNTING_`, `PEOPLE_`, `PROJECT_`, `FACILITY_` and `COMMERCE_ALL_ORGANIZATIONS`, and
   `get#PartyOrganizationInfo` honors all five. F1 then dropped the permission half and F2 replaced "honors all
   five". What stands is the row: an admin row that carries only `MANTLE_ACTIVE_ORG` is the whole form.
   - Calls for now: the Accounting, People and Projects admin rows carry only `MANTLE_ACTIVE_ORG` (Accounting's
     does: `mr-boss/data/BossAccountingSetupData.xml:214-217`); the 14 Mantle sites that read `PEOPLE_` or
     `PROJECT_ALL_ORGANIZATIONS` alone test for an admin row instead; and `PartyServices.xml:704-717` changes as F2
     describes.
   - Every facility for an admin, which `FACILITY_ALL_ORGANIZATIONS` gave together with the row
     (`Warehouse.js:103`, `Manufacturing.js:63`, `withoutFilterOn`), now needs only that the row's sets filter no
     Facility record. That holds, and F3 keeps it, because `MANTLE_ACTIVE_ORG` gets no Facility row.
4. **Admin rows with no active organization (R4): unfiltered, as today.** David: "Unfiltered, as today".
   - Calls for no seed change. It does need a line in the docs and a test, so the next review does not report it.
   - After F1 this is no longer an exception to explain. It is the rule for every area admin, with or without an
     active organization.
5. **Facility (R4, U4): the ancestor rule on stock work only, with a third-party term elsewhere (F3).** David:
   "Stock work only". As first answered: Facility is filtered by `filterFacilityIds` in `MANTLE_USER_ORG` and stays
   unfiltered in the sets used for trading screens. Every facility for an admin follows decision 3 and F1.
   - F3 changes where the rows go, because `MANTLE_USER_ORG` is carried by every BOSS app: the plain rule moves to
     a new set that only Warehouse, Manufacturing and Maintenance rows carry, and the Facility row in
     `MANTLE_USER_ORG` becomes the ancestor rule or a third-party term. The seed rows, the new context value and the
     tests are listed under F3.
   - View work: the rows then compare `facilityId`, not `ownerPartyId`. With both patches applied, 24 Facility
     members in 19 views have no `facilityId` alias of their own; 10 are required members and need one alias line
     each, 14 are optional and need `filter-through` (decision 6). The list is in
     [followup/member-aliases.md](followup/member-aliases.md). The three `facOwnerPartyId` aliases in patch 02
     (TimeEntryRiskClass, RequestAndFacilityAndStatus, WorkEffortAndFacilityAndOwnerDetail) serve the row as it is
     today and are not needed after this change; they do no harm.
6. **Optional members in views (W2, W4 to W7, W9, W10): `filter-through` per view.** David: "filter-through per
   view". The XSD change in W11 comes with it.
   - Calls for: W11 first (the attribute on `member-relationship` in `mr-entity-definition.xsd:529-538`); then W2
     (PROD through OPRT), W4 (SHIS, OHDR, SPRS through SHMT), W5 (AOITM through AST), W6 (PRD through OITM), W7
     (RITM, OHDR through RTNH); then the optional members decisions 5 and 7 add, and the 16 W10 views when each is
     first used.
   - How the engine reads it (`mr-moqui/crates/moqui-core/src/user/filter.rs:328-340`): the member named must be a
     required member, of a different entity, and a filter of the find must apply to that entity. Two things follow.
     An optional Facility cannot go through another Facility member, so origin and destination facilities go
     through the shipment or the asset. And W5 works in `MANTLE_USER_ORG` only once Asset has a row there, so
     decision 7's Asset row comes before W5.
   - The note under the W table that proposed a null-primary-key branch as the general rule is withdrawn. Rows
     whose optional member is absent stay visible with `filter-through`, which is the point of the choice.
   - W9 (FindPartyView, ContainerAndAsset) was "leave or decide". Decision 7 decides it: once Asset has a row in
     `MANTLE_USER_ORG` those two views are refused under BOSS rows unless their Asset member is filtered through
     a required member whose entity is filtered. FindPartyView has one (Party). ContainerAndAsset and LotAndAsset do
     not: Container and Lot have no organization row in any set, so `filter-through` has nothing to go through
     there. Those two need a Container and a Lot row, or the Asset row a null branch. The answer does not settle
     that, and it is small.
7. **Asset in `MANTLE_USER_ORG` (U2) and Request (U6): add both rows.** David: "Add both rows".
   - Asset: the Marble row's form, owner in `filterOrgIds` or facility in `filterFacilityIds`
     (`mr-marble/data/ZmeMarbleErpSetupGroupsData.xml:298-299`). Five views need Asset aliases first, counted
     with both patches applied: `AssetIssuanceAndOrderPart` (required member, two aliases, and it also needs a
     `filter-through`), and four with an optional Asset member that go by decision 6: `ReturnableReceiptView`,
     `FindPartyView`, `ContainerAndAsset`, `LotAndAsset`.
   - Request: `organizationPartyId` in `filterOrgIds`, in `MARBLE_USER_ORG` (Marble Find Request is the find with
     authz on) and in `MANTLE_USER_ORG`. Four views need one alias line each, all on required members:
     `StoreOrderChangeView`, `CaseClockRequest`, `CaseRequestParty`, `CaseStatusChange`.
   - To check before the Request row goes in: requests whose `organizationPartyId` is empty would be
     hidden unless the row has a null branch. `mr-mantle/entity/Request.eecas.xml` keeps the field filled; whether
     every way a request is made goes through it was not checked. The client
     rows are not touched: `BOSS_PROJECTS_CLIENT` carries only `BOSS_PROJECT_CLIENT`
     (`mr-boss/data/BossSetupData02Projects.xml:211-212`).
   - WorkEffort, TimeEntry and RateAmount were not part of the answer and stay as they are (code rule by design).
8. **Patch 02: apply it.** David: "Apply it". The aliases for views nothing finds yet go in now, once the test
   passes. It passes (section "Patches"). Applying and committing stay with David's local agent.
9. **Sealing (R6): guard authz writes.** David: "Guard authz writes". A guard on who may write authz rows, so a
   rule that moves from a sealed permission to an authz row keeps the protection its seal gave.
   - Calls for: a check beside the sealing checks (`mr-moqui/crates/moqui-core/src/service/security_checks.rs:92-116`)
     on writes to `ArtifactAuthz`, and to the rows that decide what an authz row means: `ArtifactGroupMember`,
     `ArtifactAuthzFilter`, `EntityFilter`, `EntityFilterSet`. It needs a mark for which artifact groups are
     sealed, and the same right to write them as granting a sealed permission needs today. It has to hold on
     writes made with authz off too (X7 shows an app service writing a sealed permission that way).
   - Order: before the first sealed rule moves. F1 makes that soon. The twelve all-organizations permissions are
     sealed today, and once they are dropped an admin row is the grant of every-organization scope, so the guard
     has to be in place before the first of them goes. The framework's 34 sealed permissions (P1-06) follow.

## Patches

In `patches/`. Both are `git diff` output against mr-mantle `ed780ea` and apply cleanly with `git apply`, alone or
one after the other (checked on a scratch copy). Each added line follows the convention already in
`mr-mantle/entity/order/OrderViews.xml:361,377,389`: the comment `<!-- for the organization filter, only compared -->`
and an alias with `default-select="false"`, which the engine leaves out of a find that names no fields
(`mr-moqui/crates/moqui-db/src/sql/view.rs:231`).

**`01-view-filter-aliases-in-use.patch`**: 7 files, 20 aliases in the 10 views found with authz on.

| View | Aliases added (member, field) |
|---|---|
| `FacilityShippingReservationSummary` | OITM `organizationPartyId`, `buyerOrganizationPartyId`; AST `ownerPartyId`, `facilityId` |
| `FacilityShippingSummary` | OITM `organizationPartyId`, `buyerOrganizationPartyId`, `orderItemSeqId` |
| `OrderItemAndPartSummary` | OHDR `organizationPartyId`, `buyerOrganizationPartyId`, `orderId` |
| `ShipmentItemSourceOrderItem` | SHMT `fromPartyId`, `toPartyId` |
| `AssetIssuanceLotSummary` | AST `ownerPartyId`, `facilityId` |
| `ReturnItemQuantity` | RTIT `returnVendorPartyId`, `returnCustomerPartyId` |
| `AcctgTransEntryReceiptSummary` | AST `ownerPartyId` |
| `CarrierShipmentMethodDetail` | CPTY `ownerPartyId` |
| `AssetAndProduct` | PROD `ownerPartyId` |
| `AssetPoolStoreDetail` | PDST `productStoreId` |

**`02-view-filter-aliases-not-in-use.patch`**: 13 files, 32 aliases in 21 views that nothing finds with authz on
today: FinancialAccountAndOwner, InvoiceItemAndDetail, InvoiceItemOnlySummary, InvoiceProductSalesSummary,
FacilityAndPartyDetail, TimeEntryRiskClass, ShipmentCountByItemSource, AssetSummaryCategoryFeatureView,
ProductAndFeatureAndFeatureAppl, AssetReceiptAndOwner, RequestAndFacilityAndStatus, RequestItemAndProduct,
WorkEffortAndFacilityAndOwnerDetail, WorkEffortDetailAndPartyDetail, TimeEntryAndWorkEffortPartyDetail,
StoreReturnItemView, InvoiceDuePortionOpen, ReturnableReceiptView (Shipment only), BudgetItemAndDetail,
ProductLastCount, AssetIssuanceAndOwner. One line was left out on purpose: ReturnableReceiptView's Asset owner,
because that member is `join-optional` and an alias would drop rows without an asset. AssetIssuanceAndOrderPart is
not in the patch because it also needs a `filter-through`.

**How they were checked, and what was not:**

- `make_patch.py` adds a line only when the member is not optional, the field exists on the member's entity, the
  field is not already aliased and the name is free. It checks that every file is still well-formed XML.
- `check_patch.py` runs the scan's model of the filter engine before and after. Patch 01: all organization and
  `COMMERCE_STORE` pairs of the 10 views now read "filtered"; 4 pairs still refuse, all `BOSS_PROJECT_CLIENT`, by
  design; no other view changed ([patches/check-used.md](patches/check-used.md)). Patch 02: 21 views patched; 10
  pairs still not filtered, 8 `BOSS_PROJECT_CLIENT`, 1 `CALC_NO_PAYROLL`, and the one left out on purpose; no other
  view changed ([patches/check-unused.md](patches/check-unused.md)).
- With both applied, no view has two aliases of one name.
- The check above is a model of the engine written for this review, not the engine itself. The next part is the
  engine.

**Tested on a running server (Dec 18, on David's word).** Full tables are in
[patches/test/test-results.md](patches/test/test-results.md); the test is
[patches/test/ViewFilterAliases.spec.js](patches/test/ViewFilterAliases.spec.js).

- Setup: mr-moqui `5f70fc8` built in a scratch copy with mr-mantle, mr-marble, mr-boss and mr-pass; `./moq test`
  with an embedded PostgreSQL and the full seed and demo data. The test makes two organizations with one user
  each, and for each a warehouse, product, asset, approved sales order with reservation, shipment, issuance,
  return, receipt with ledger entry, carrier and two stores. It finds each of the 31 views with authz on as each
  user under the Marble Shipping area (`MARBLE_USER_ORG`, `MANTLE_ACTIVE_ORG`) and the BOSS Warehouse area
  (`MANTLE_USER_ORG`), and `AssetPoolStoreDetail` under BOSS Commerce (`COMMERCE_STORE`).
- Result: **unpatched 1 of 5 checks pass, with patch 01 3 of 5, with both patches 5 of 5.** With patch 01 alone
  the two failing checks name only patch 02 views.
- W1 reproduced and fixed: unpatched, both reserved lists of the Marble Shipping dashboard find are empty for a
  user whose warehouse has a reservation; with patch 01 the user sees the line, with the same summed quantity as
  the find with no filter, and nothing of the other organization.
- Refusals under the BOSS area reproduced and fixed: unpatched, 7 of the 10 patch 01 views and 3 of the patch 02
  views with fixture rows return nothing to a user who owns a row; patched, each returns the user's own row and
  not the other organization's (14 views have fixture rows; all 14 read [1, 0] under both areas).
- Terms that were dropped now apply under Marble: `CarrierShipmentMethodDetail` and `ReturnItemQuantity` showed
  the other organization's rows before and do not after. In the demo data this also hides rows a user saw before:
  for example `ReturnItemQuantity` 4 rows to 1, `RequestItemAndProduct` 6 to 0, `InvoiceProductSalesSummary` 9 to
  0, `WorkEffortDetailAndPartyDetail` 98 to 87. That is the filter doing its work for a user who is in neither
  demo organization, and it is the visible change the note in section W warned of.
- `COMMERCE_STORE`: unpatched, a user limited to one store sees the pool link of their organization's other store;
  with patch 01 only their own store's.
- Every new alias can be selected and filtered on (valid SQL for all 52), and no find of the 31 views errors.
- **Limits of the test.** 17 of the 31 views have no fixture rows (the demo data has none or few for them), so
  for those the run shows valid SQL and no error, and the static check is what says no refusal remains. Under
  BOSS, `FacilityAndPartyDetail` and `RequestAndFacilityAndStatus` return no rows to the test users before and
  after, which is right if the Facility owner filter hides the demo rows, and the run cannot tell that from a
  refusal. Four views got only Asset aliases (`AssetIssuanceLotSummary`, `AcctgTransEntryReceiptSummary`,
  `AssetReceiptAndOwner`, `AssetIssuanceAndOwner`); their other filters already kept the two test organizations
  apart, so the run shows no harm from the new term and does not show it working by itself. The test uses two
  areas and four groups, not every group.
- **One thing patch 01 opens that David should know before it goes in.** Under a BOSS area `AssetAndProduct` is
  refused today. With patch 01 it is found, and the test user then sees 7 assets: their own and 6 of the demo
  organization whose products have no owner. That is U2 showing through: Asset has no row in `MANTLE_USER_ORG`.
  Nothing in BOSS finds that view with authz on today (W8 lists Marble screens only), so no screen changes, but
  the Asset row of decision 7 should follow patch 01 closely, before any BOSS find moves to authz on.
- **The existing tests do not change.** The regression specs of mr-mantle, mr-marble and mr-boss were run with both patches on and again with none (850 specs, 5,739 features, 4 workers, about 15 minutes each). With the patches: 5,563 passed, 22 failed, 154 skipped, one spec setup failed. With none: the same 22 features and the same setup failed, and the only difference is the new test's own 4 checks, which fail unpatched as they should. No feature fails only with the patches. The 22 were not traced one by one: this machine has no Chromium binary for PDFs (the test log says so at start), and most of the 22 check a stored PDF or a send that waits for one, so they are failures of this environment and not of the views. The runner also lists the same 8 specs as over 15 seconds in both runs. Lists: [patches/test/suite-comparison.md](patches/test/suite-comparison.md). Acceptance specs were not run.

**Patch 02 is decided: apply** (decision 8). Its test passes, so both files are ready for David's local agent to
apply and commit, 01 then 02. The test file can go in `mr-marble/test/` with them; it needs both patches to pass.

The views that need `filter-through` (W2, W4 to W7, W9) and the additions in section U are described and not
patched. They are decided now (decisions 5 to 7) and not built: David has not asked for them.

## A possible order of work

Rebuilt on Dec 18 around the answers, F1 to F3 included. No step waits on a decision.

1. Apply patch 01, then patch 02, with the test (decision 8). Both are tested.
2. Close the three reads by id (U1 ExpiredContactOther, U3 FindJournal, U5 BankFiles), and take the class A moves
   M1 to M4. None of these waits on a decision.
3. The guard on authz writes (decision 9) and the XSD change for `filter-through` (W11, decision 6). Both are
   small framework changes that later steps stand on, and F1 needs the guard before any permission is dropped.
4. The seed and view work that makes the filters complete before any service reads through them: the
   `filter-through` views (W2, W4 to W7), the Asset and Request rows with their view aliases (decision 7), the
   Facility rows with the new stock set, the new context value, the 24 view members and the U4 rows (decision 5
   and F3), and the U3 and U7 organization rows. Each is testable under Marble and CalcGrid, where finds already
   run with authz on, in the way the patch test does it.
5. The organization pick (F2) and the admin row as the every-organization rule (decision 3 and F1), with the note
   on SEC-BOS-02 in the security review. Then the view-only rows (decision 2). An area at a time.
6. `ScriptLib` gets the authz-on `find` (decision 1) and areas move over one at a time, each with a
   before-and-after test of who sees what. Start with an area whose views are all done and whose library is small.
7. Class C filters last, on the `BOSS_PROJECT_CLIENT` pattern.

## Files in this folder

- `Authz-Review.md`: this report.
- `permissions-by-class.md`: all 317 permissions with class, sites read and a one-line note, built from the parts.
- `parts/`: the eight part files, the common brief, the per-part site lists (`sites/`) and the helper scripts.
- `scan/`: `scan.py`, `tags.py`, `authz-scan.md` and `authz-scan.json`.
- `patches/`: the two patch files, the two scripts, the check tables and the logs.
- `patches/test/`: the test of the patches on a running server: `ViewFilterAliases.spec.js`, `test-results.md`,
  `test-results.json`, the three run logs (`final-unpatched.log`, `final-patch01.log`, `final-both.log`),
  `make_results.py`, and for the existing tests `suite-comparison.md` with `compare_suites.py`.
- `followup/`: `member-aliases.md`, the view members decisions 5 and 7 touch, with the script and its output.
- `authz-review.zip`: everything above in one file.
