# Authorization review implementation

This record follows the December 18, 2026 decisions in [the review](../archive/Authz-Review.md). The review and the two patches were supplied separately. The repositories have independent histories. Commit identifiers below belong to the named repository.

## Decisions and deployment

* F1 and F2 replace twelve organization switches with the effective grant on the application root. An unconditional active-only administrative grant covers every internal organization until the user chooses one. When that selection is outside the user's memberships, other roles continue to see their own organizations. The 38 Marble and nine CalcGrid dual bindings apply the active filter only to a membership. A protected area grant also supplies that area's exceptional actions. Independent state, segregation, identity, private record and payroll checks remain authoritative. This intentionally supersedes SEC-BOS-02 for Accounting.
* F3 applies the nearest owning ancestor to facilities. Warehouse, Manufacturing and Maintenance require a facility of the working organization. Trading users can use outside facilities, including an ownerless tree. A missing context is not a third-party grant. A foreign-only lot has stock and cannot qualify as empty. Container placement and unplaced-container behavior follow Warehouse.
* Requests without an organization require an appropriate administrative, filing or workflow relationship. HR cases, project clients and restricted support queues have separate rules. BOSS Commerce follows StoreStaff. Marble uses organization scope on store reads and retains the existing service restrictions on writes.
* Apply the framework and components together. Initialize new entity fields and reload the changed setup data. On an existing deployment review local overrides and remove obsolete grants for the retired switches. Compare existing bindings against the seed, including action, condition and row sets. Seed data alone cannot remove locally created rows.
* Drain old delegated work before upgrading. Legacy unsigned queue records cannot supply a trustworthy identity. Review and resubmit required operations under an authorized identity. Do not convert a rejected operation into a system job. Keep signing keys available to submitting and executing nodes.
* On a new installation, the first administrator can join ADMIN and optionally ADMIN_ADV during initial setup. The setup secret or local-client check and the lock on the seed account still apply. For an unassigned sealed permission such as VAULT_RECOVERY, establish the first holders through trusted installation data. An ordinary disabled service call cannot grant it.

## Batches and focused evidence

| Review | Repositories and changes | Independent review and focused results |
|---|---|---|
| W11, U1, U3, U5, X1 | Framework 6a5e3d322, Mantle 1b0e22d6 and 01b2e30b, Marble 9244fd25. Party joins, journal ownership, payment methods and server-side card replacement. | Patches and validation. 33/33 direct checks. ReturnViews validates against the updated XSD. ShipmentAndCarrierViews has six pre-existing alias ordering errors. |
| W1–W10, U2, U4, F3 | Mantle 0f129c54, BOSS 0a309870, Marble 7aad5eb1. Both supplied patches, required aliases, optional joins, stock and trading sets. | Patches and validation. 51/51 view checks and 23/23 facility checks. |
| R1 queued work | Framework 50de8f68e, Mantle e555ebf3. Capture the authenticated actor and scope, rebuild authorization on execution and pin the selected organization. | Validation. 57 Rust checks and 22/22 focused features. Follow-up covers trusted load continuations and persisted signatures. |
| R6, R7 | Framework b88827cc1, Mantle 97fc615e, BOSS ef438548, Marble 0aafd263. Guard changes to grant definitions and filter meaning. Check the winning root grant and the actual credential. | Validation and patches. 62 Rust checks, 8 type generation checks and 63/63 focused features. |
| U3, U6, U7, U9, X2 | Mantle edcac258, BOSS 526e0490, Marble 57a1f8b5. Ledger and HR rows, DefaultSettings, payroll origin, requests and HR exceptions. | Patches and validation. 99/99 ledger and People checks, 85/85 request checks. |
| X9 | Mantle 96b5a088, Marble 0b6c2439, BOSS 6ecb5806. Resolve the current queue and check team ownership before allowing assignment or direct access. | Patches. 64/64 focused features. |
| F1, F2, R4, R7 | Framework bf593dd57, Mantle a8090156, BOSS 6ecb5806, Marble 9b51d65f. Protected roots, conditional bundle bindings, organization picker and independent member lists. | Patches and validation. 225/225 domain features. The combined 150/151 run caught an incorrect Warehouse member expectation. Corrected and rerun with the project and audience cases, 179/179. |
| U8–U11, X10 | Mantle 03a094f9, BOSS dca7ae50, Marble d01859a2. Parent store and owner configuration filters, organization-only Marble reads, request file audience. | Patches. Store specs passed in the combined run above. Request and account cases passed in the 179-feature rerun. |
| R1, R3, M3 | Framework 20b5fb4b2. Checked shared calls and probes, authenticated queue records and restore trusted import continuations separately. Audit, backup and owner policies check the requested action or parameter. | Validation. The fresh installation passed all 46 framework features across ScriptLib, audit, backup, owner, alert and report specs. |
| M5, R5 | Mantle a7d9b0fb, Marble ee389362. Apply organization limits to purchase, return and return reason policies. | Patches and requirements. DocumentScope and MarbleAccess passed all 22 features. |
| X1, F3 | Mantle b2ee4c53 and 5c7b9eda. Exercise card replacement through both REST routes and use the inherited facility owner on inventory requests and shipment loads. | Validation and patches. All 10 card and 58 facility features passed. |
| R1, R2 | Framework 380b94b6d and 645ff3c4c. Pass the effective decision to children, isolate explicit spec fixture grants and classify record visibility and incident lists as reads. | Requirements, validation and patches. 65 Rust checks and the parallel execution check passed. ProductsAccess and ReaderGrants passed. |
| R1, X7 | Framework cd7a4ab64, Mantle bd748f3a. Seed existing recovery codes, bind Git event handling to trusted dispatch and run the follow-up rules for accepted task changes. | Patches and validation. All 84 credential, Git, project item and message features passed. |
| M7, R5 | Mantle d555480b. Establish the working organization for direct calls, share it across accounting policies and verify payment run authority before internal bank output. | Validation and patches. All 210 features passed across 21 specs including concurrent settlement and payment output. |
| R1, X10 | Mantle ded0c2a3. Bind the confirmation file, order link and delivery update to the originating order. | Patches and validation. OrderConfirmations, StorelessOrderConfirmation and SalesPortal passed after fixing draft claim recording. |
| R1–R5, R7, M1–M2, M4–M10, X3–X4, X8 | Mantle 795482eb and BOSS 095770ef. Add reader actions, service grants, area filters, conditional bindings, assignment rules and guarded client writes. | Requirements, patches and validation. The final focused rerun passed all 57 features across eight specs, including ProjectsAccess, SalesAccess, ServiceGrants, ReaderGrants and AreaAssignments. All 579 source bindings matched at that commit. |
| R6 | Framework 825ccd00d. Permit only the new account's exact initial memberships during bootstrap. Require recent authentication for manually editing an SSO link. | Validation. The focused Rust run passed all 55 tests including bootstrap, SSO, entity rules and chat. |
| R1, R6 | Framework 36d1c3f33, Mantle 9bb44189, BOSS 0da2c182. Verify the worker's pending job, restrict internal sends and results, and exercise grants as the correct caller. Test grant setup now uses authorized holders. The vault recovery test temporarily changes its isolated test configuration for the first grant and verifies restoration. | Validation, requirements and patches. The two overlapping selections passed 195/195 and 275/275. Both Rust lints passed. No script warnings or errors, no screen parse failures. |
| R1, R6, R7 | Framework 4ae6dbc29 and 176a38772. Test effective dates with an ordinary group, guard inbound bridge writes and sender identity, authorize map files and the sign-in notice, and install test policy under an administrator. | Patches, requirements and validation. Six CLI checks, 178 features in the 27 affected server specs and 10 further device and bridge checks passed. |
| R6 | Framework 6de1cbbb7. Check current binding authority before a protected delegation. | Independent review and 11 AdminAccessServices features passed. |
| R1–R7, M1–M10 | Mantle d0d9e0df, BOSS fce543b6, Marble ef3b213a and PASS 1c39152. Align grants for queued services, keep posting preferences scoped to the checked transaction, restrict shared shipments to the seller's lines, and reserve automated lead intake for the mail rule. | Patches, requirements and validation. Focused results include 24/24 for cost close, sales intake and service grants, plus 3/3 for Marble BrowserSmoke. |
| R1 | Mantle 7afebef2. Scope internal Smithy review and pipeline lookups to the authorized project. | Requirements and validation. The affected Smithy specs passed, including all five SmithyMirrors features against the rebuilt framework. |
| R1, R6, R7 | Framework 9f03b96f5. Stop inheriting a previous identity's authority, limit delegated Git, mail and chat work, and exercise host calls as authorized users. | Patches, requirements and validation. The final Rust rerun passed 42 core, 16 Git, seven host and one embedded test. The four AssistAct features passed within the existing budget. |

## Findings with retained safeguards

* W10 requires a populated, cross-organization check of every new caller of an unused view. Recheck InvoiceOrgPaymentApplicationSummary, InvoicePaymentApplicationSummary, FacilityAndOwnerDetail, FacilityAndOwnerRoleDetail, OrderHeaderPartFacilityStatus, AssetLocationOriginDetail, AssetLocationOriginProductUomDetail, AssetLocationProductUomDetail, ShipmentMinOrder, ShipmentMinReturn, ShipmentReceiveFindView, ShipmentShipFindView and WorkEffortProductionRunDetailFind before first use. Select the columns of every optional member in that test. A filter-through target must be a required, independently filtered parent. The dormant InvoiceProductSalesSummary must also restrict historical product costs by organization before use.
* U9 (V2-07 through V2-13) retains parent checks on Party, shipment and ledger details, personal and shared Calendar access, and HR owner checks. OrderChangeRequest uses the organization stamped on its Request. No additional CalcGrid offering was opened.
* U10 leaves the generic Mantle REST resource administrative. The separate self-service and Git endpoints have named operations enforcing identity and repository checks. Before delegating entity access, review the 28 operations flagged without row coverage.
* U11 retains individual guards on the five signed-in service groups for limits, maintenance imports, marketing configuration, Sales scope and attendance. My Account uses personal ownership and external audience checks. Maps uses its owner and sharing rules. The Phone component from the original inventory was absent in the checkout.
* X5 keeps screen permission metadata for display. The status engine checks a configured transition permission. A registry permission identifier is data for the component consuming it. None of these is a substitute for service authority.
* X6 keeps AgentAdmin separate from navigation. Unseeded tiers and gateway permissions are opt-in. The demo-only ExamplePerm carries no production authorization. Custom read grants must remain distinct even where seed data pairs readers and writers.
* X7 retains the Projects settings manager check and the restriction to explicitly changeable staff groups in set#SshAccess. SSH_GIT is not in the sealed list. This route cannot choose a client, another app or the instance administrator group.
* Class D and the record-specific portions of E remain domain checks, including ledger side, return state, approval limits, self-approval, external audience, ownership, sensitive fields and the rights of a different actor. Payment run approval, method approval, product cost approval and reversing shipment also have service entry grants. See [the permission inventory](Permissions.md) for the individual references.

## Interpreting the service grants

The role registry includes the type, action and conditional row sets of each registered allow. It does not offer a launcher denial or a conditional grant as a transferable permission. ServiceGrants compares the persisted bindings with the source grants and checks a role composed from multiple groups. A protected grant still requires the authorization change guard.

The two BOSS service seed files identify 377 operations under 80 permissions. An area launcher denies an operation unless its authorization service confirms the permission for that exact operation. The normal writer grant is an inheritable allow. This lets the service use its row filters on children and lets a specific denial intervene. An inherited always-allow on a manager screen, explicit trusted work or a direct call through another component may follow a different path. Domain checks on these paths remain necessary.

* For M1 and X8, Sales and Marketing settings navigation, Insight operations, Commerce orders and kiosk punches ask the effective grant. Changing setup, using a device or reaching another person's data has additional requirements.
* For M2 and M5–M9, check the service name as well as the permission. The same permission may guard an entire operation, one field in another operation, and a different person's eligibility in a workflow. Keep the latter two checks. A policy inherited from a parent is resolved by key for the authorized child's business calculation. That inheritance gives no general read of the parent's books.
* Nineteen class B permissions retain a domain gate alongside area and row checks. Fourteen are reads shared by access decisions, lists or reports. Catalog administration retains its settings and organization checks. The other four allow alternative routes. Method cost editing and approval also depend on product authority. A location edit can follow Sales account access. Expense management depends on whose expense is being managed.
* For M4, X3 and X4, a manager needs a qualifying grant on Projects or a management action. A client remains subject to the client audience. Only the guarded client operations and their named nested writers can make the listed changes to Mantle records.
* For M10, the area filters constrain maintenance assignments, requester records, bookable resources, Sales assignments and forecasts, project work, price directions, shifts and issued pay. HR, compensation, and record-specific rules still apply. Filters for one role do not serve as a global restriction on a person's other roles.
* The server spec fixture exists only in a context created for a JS spec. An explicit disable at the root of a spec can supply an ordinary inherited allow to synchronous fixture work. This fallback cannot authorize a permission probe, a queued operation or an actual request. Use authorization-enabled tests for entry and cross-role decisions.
* The checked find helpers enforce row filters. The original find helpers still disable entity authorization. Retained callers must establish their own authority and constrain the rows before exposing results. This distinction matters for key lookups, system data and writers that need the previous value of a restricted field.

## Reproducing the service inventory

From the framework root run `python3 -I plans/authz-review/service_calls.py /tmp/service-calls.tsv`. The inventory assigns the call location, identity, authorization mode, direct grant candidates and inheritance candidates to a review batch. A dynamic target or an explicit bypass needs review of the caller. A static candidate does not prove that the grant wins at runtime. Use focused user tests for that decision.

The post-regression scan found 19,148 call sites, 7,959 service definitions and 1,147 grant records. It identified 1,681 dynamic targets and 1,401 explicitly disabled calls. These groups overlap. The scan counts code patterns, including internal operations and configuration, and cannot certify the runtime result of every call. Its batch assignments are based on the source path.

## Regression results

The two requested regression runs both exited with failures. Follow-up checks ran only affected specs, Rust tests and the parts of the Rust workspace that had been skipped after the first failure. The results below distinguish the original runs from those checks. No acceptance suites ran.

| Suite | Original result | Focused follow-up |
|---|---|---|
| Framework server | 1,375 passed, 30 failed, 83 skipped and 12 setup or cleanup failures | All 27 affected specs passed. WikiPageTypes also passed 10/10 after the final changes. |
| Framework client | 771 webroot, 97 Dev AIDE and 200 live client assertions passed. Several timing limits failed. | MapsPackages, WebrootVue, ShellSync and AssistAct passed within the individual limit. The aggregate framework server and client timings exceeded the hard limit in the full run. See the follow-up below. |
| Application server | 5,714 passed, 214 failed, 157 skipped and 4 setup or cleanup failures across 903 specs | Of 118 affected specs, 115 passed focused checks. The remaining three are in the follow-up below. TodayPanel, CommonsSettings, PeopleChecklists and DropShip passed within the individual limit on rerun. |
| Application client | 48 passed with one setup failure | Marble BrowserSmoke passed 3/3 after fixture updates. |
| Security proofs | Framework 73 passed and 11 skipped. Applications 31 passed and 3 skipped. | No failures. |

The release build, `cargo lint`, `cargo lint-min`, XML parsing and whitespace checks passed. Script lint reported zero errors and warnings in 6,919 files. Screen expression lint had zero parse failures across 2,606 files. The lint inventory still reports 224 references to entities without definitions and 199 expression sites with a Groovy idiom or other hazard.

The original logs are local build outputs at `target/authz-review/regression-framework.log` and `target/authz-review/regression-apps.log`. The focused logs in that directory are separate runs and their feature counts overlap.

## Follow-up, December 18 (late)

The merged tree had run both suites after the results above (local logs in `target/authz-merge/`): `test-framework` passed every step, and `test-apps` passed 6,048 of 6,051 server features and both client steps with the three deferred specs left out. `AudienceBackfill` failed on a file the scratch layout lacked and two `CommonsSettings` features were interrupted. Each passed alone twice.

The three deferred failures had three causes:

* **AccountingReporting.** The embedded panel asked `ReportServices.check#DefinitionRead`, whose verb made it the action all. Framework 9f03b96f5 had already declared it a view.
* **AccountingReceivables.** A draft invoice asks its approval kind's hook whether it needs approval. `answer#ApprovalKind` was the action all, so a finance reader was refused every draft invoice and bill, and the page said it was not available. The hooks of every kind only read, and now declare the view action.
* **AccountingPeriodClose.** The spec rendered with authorization off. Decision: a finance reader has no grant on Period close, as the access walk already had it. The spec now checks the refusal.

A read whose verb is not view, find, get or search is refused to a view-only reader unless it declares `authz-action="view"`, and a caller that catches the refusal hides it. The same pass found and fixed:

| Read | Who met it | Commit |
|---|---|---|
| `MarketingReportServices.count#SalesVisits` (and `count#Visits`, `count#StoreConversions`) | A Sales report reader's funnel showed no visits | Mantle e59e7cc7 |
| `DriveServices.list#FolderView` | A catalog reader's Files panel left out files kept only in the record's folder | BOSS 6e72a4f7 |
| `LedgerServices.get#OrganizationFiscalTimePeriods`, which makes the missing periods of a day | A reader who was first to ask for a new period. The periods are now made as the system, for an internal organization | Mantle 9c319029 |

Accounting's screens now log such a refusal as a warning. The preview, validate and resolve services keep the action all: on the Accounting reader screens only an editor's transitions call them.

A view no longer evaluates one filter map several times in a find, and the Sales order filter reads fewer columns. For a change operator with 4,000 open orders a find of order headers and parts went from 137 ms to 36 ms. The cost still grows with the open orders. See [Remaining-Work](../Remaining-Work.md#sessions-notifications-and-security).

The acceptance access walks and two Accounting browser walks ran for the first time since the review. They found two more defects, both fixed:

* A period closed by an approver left no marker on the dashboards. The report engine asks for a grant of its own on business events, and the nested call was checked although its caller had turned authorization off. The marker is now written as the system (Mantle 7989f98b).
* A reader could not submit a report's options, review selected invoices, preview statements or choose an organization from Accounting's sections. A transition with actions counts as an update. These four change no record and are now views (BOSS c3258ec1).

Three walk fixtures predated the review and were updated (BOSS 862f4f9d): the wording of a refusal, a product of the seller's own for the Sales walk, and the first holder of the sealed recovery permission.

Several Mantle specs still log a refused `record#BusinessEvent` or `cancel#FailedConfirmationSend`. They call a Mantle service with authorization off and no grant above it, which does not carry over to work registered for after the commit. (Both refusals reached users too and are fixed: the failed confirmation on December 20, mr-mantle 6363dd56, and the business event on December 25, eb969bf63; each is registered as the system.)

| Check | Result |
|---|---|
| Application server, release build, with the three deferred specs | 6,089 of 6,092 passed. Three `TodayPanel` features were interrupted in the full run and pass alone ([Remaining-Work](../Remaining-Work.md#system-and-tools-apps)). Every component is within its budget |
| Application client and proofs | 51 and 31 passed, 3 skipped, no failures |
| Framework, debug build beside another suite | All 1,492 server and 1,068 client features and the proofs passed. One Rust test, `ssh::apps_runs_the_terminal_client_over_ssh`, failed under that load and passed alone twice. The timing limits failed there and say nothing: a quiet release run of the merged tree had 49.8 s for the server specs, over the budget of 43 s and within the hard limit |
| Acceptance, by name | The nine access and isolation walks (80 features) and the close and reports walks (4) pass. No other acceptance test ran |
| Lints | `cargo lint`, `cargo lint-min`, services, scripts and screens pass. The entity lint reports its 45 known errors |
