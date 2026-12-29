# Relationships and foreign keys before 0.1.0

> Archived 2026-12-18 after approval and implementation. The [practices guide](../../docs/dev/Practices-App-Dev.md#relationships-and-foreign-keys)
> carries the rules. The independent MySQL transaction issue remains in [Remaining-Work](../Remaining-Work.md#data-model-before-010).

## Implementation

Applied the [221 constraint decisions](Relationship-Changes.tsv), corrected both key maps and disambiguated the seven
lookups. Added 1,022 navigation relationships with no foreign key. Five of these came from tracing the writers for a
kiosk's last device, a checkout's suggested address and three configurable LLM feature bindings. A held forum message
can become a post or the root of an issue. Both paths use a CommunicationEvent.

| Scope after changes | Explicit one | Explicit one-nofk | Unlinked IDs | Lint errors | Known findings |
|---|---:|---:|---:|---:|---:|
| Framework with dev | 675 | 762 | 59 | 0 | 4 |
| With add-ons | 3,703 | 2,156 | 142 | 0 | 45 |

The remaining 142 are the 103 codes and fields without direct targets, the 31 holds below and eight inconclusive
cases. The latter are clientId on AgentConversation and AgentToolCall, providerInstanceId on AgentConversation and
TerminalSession, FormInvitation.policyId, AgentPresenterRequest.chatMessageId, DatabaseAudit.runId and
CallLeg.cryptoDeviceId. A leg needs the user's key as well as the device ID. Its row does not contain that key.
Only the five resolved log findings were removed from each baseline.

A fresh load caught two ordering dependencies. The People training event manager now loads after WepTraining, and
the record link registrations load after all their content types, including the accounting and inventory seed files.
The import fixtures now exercise a price's agreement item, a meter reading's product meter and a pay detail's
adjustment service. The login restart check compares Java's UTC wall times and target instants as UTC timestamps
before hashing the JSON in both targets.

### Verification on fresh databases

PostgreSQL 18 and MySQL 8.4 each loaded 101,227 records from the same 553 files with no skipped files.
Each catalog had 3,703 foreign keys. All 187 new or promoted keys matched the ordered columns in the field list
and had an index starting with those columns. All 34 relaxed constraints were absent. On each database a null
putaway destination succeeded, a missing location and one in another facility failed, deleting a referenced
location failed, and a database audit row survived deletion of its action. MySQL logged error 1205 for
`create#UnsubscribeToken` and the demo confirmation email was not sent.

The 200,017-row login restart and the six applicable import evidence tests passed, including the synthetic
step 9 rehearsal on the empty Java schema. The older-writer test requires a previous release. The populated
Java rehearsal was outside this review. [Import fixtures](../../crates/moqui-host/tests/fixtures/import/README.md)
describe how to repeat the checks.

## Original findings

The following counts and recommendations describe the model at review time.

**Recommendation.** Add 155 missing relationships with foreign keys and change 32 existing `one-nofk` declarations
to `one`. Change 34 existing `one` declarations to `one-nofk` where recording who acted or keeping a log should
survive the loss of a parent. Repair two invalid maps and seven ambiguous lookups. Keep the independent MySQL
transaction audit separate.

The [field list](Relationship-Changes.tsv) is the approval list for constraints. Each line gives the finding below,
the source and target columns in order, the old and new declaration and the effect on index coverage.
For example, FA1 ties a putaway destination to **the same facility** by matching both
`facilityId` and `toLocationSeqId` to `FacilityLocation(facilityId, locationSeqId)`. A sequence alone can
name a real location in another warehouse. A nullable key still allows a policy with no destination.

## Coverage and evidence

| Scope | Entities | Existing one | Existing one-nofk | Unlinked IDs |
|---|---:|---:|---:|---:|
| Base | 614 | 659 | 408 | Included below |
| Dev | 11 | 3 | 7 | Included below |
| Framework including dev | 625 | 662 | 415 | 420 |
| Add-ons, including extensions | 820 | 2,888 | 718 | 900 additional |
| All loaded components | 1,445 | 3,550 | 1,133 | 1,320 |

The two lint runs used the existing release binary, with a disposable base and dev runtime for the first.
The application run includes the framework. The [baseline files](../../crates/moqui-devkit/entity-lint-baseline/README.md)
matched both component sets. No baseline was regenerated.

```text
moqui lint --entities --baseline crates/moqui-devkit/entity-lint-baseline/framework.json
Entity lint: 0 errors, 890 for review, 9 known, 0 retired
moqui lint --entities --baseline crates/moqui-devkit/entity-lint-baseline/apps.json
Entity lint: 0 errors, 2391 for review, 50 known, 0 retired
```

Framework `79bf7ffd2` loaded framework, tools, webroot, basic-comms, agent-code, dev-aide and example.
Add-ons were mr-mantle `b1575436`, mr-boss `89a4ec79`, mr-home `0ce3257`, mr-l10n `c0efb0a`, mr-marble
`33bc950e` and mr-pass `ea0e4a7`. The optional mr-three in addons.xml is absent from both the checkout and
the lint baselines. No test component was installed.

**How to read the counts.** The 6,003 entries are 4,683 explicit forward declarations on physical entities
and extensions, plus 1,320 lint suggestions. Exclude comments, views, reverse relationships and the dev template.
Count a composite relationship once. The [lint rule](../../crates/moqui-devkit/src/entity_lint/rules.rs#L132)
uses non-PK id and id-long fields ending in Id. It cannot identify every reference in a primary key or in text.
The earlier estimate of 5,994 omitted the ten dev declarations and counted two more add-on declarations and one
fewer unlinked ID. Two of the 900 additions extend framework entities, GitWebhook and ResourceTrash.

**Method and limits.** Checked source and target field presence, key shape, duplicate names, explicit exceptions,
group boundaries and index prefixes across the inventory. Compared similar roles, then traced selected service writes,
deletes, independent transactions and import sets for the decisions below. These are static findings, with risks
inferred from the model. Individual transactions and live constraints have yet to be exercised. Among literal,
fully qualified entity records in entity and data XML, 148 complete nonempty references across 48 proposed keys
had matching parent keys in that corpus. This checks existence only. It cannot check load order, generated data,
service calls or the other 139 proposed keys.

## Foreign keys worth adding

The groups below total 187. The [field list](Relationship-Changes.tsv) distinguishes new declarations from promotions.
The additions span 105 entities. The risk applies whenever a nonempty reference lacks a parent. Services still check the right type, owner, period and
permissions. A foreign key by itself cannot check those rules.

The largest groups are product (48), human resources (41), work (25) and request (23). Together they account for 137 of 187 proposed keys. Framework packages account for 18. The mapping checks found matching field types and no new log or content boundary violations.

### Mantle and applications

| ID | Count | Package and decision | What can go wrong without it |
|---|---:|---|---|
| FA1 | 6 | Facility. Use facility and location together for count scope, both putaway endpoints and three warehouse defaults. | A count can miss its bin or a receipt can be routed to a nonexistent location. See Putaway.js 636–646 and CountSchedule.js 76–79. |
| FO1 | 2 | Forum. Bind rules and mail routes to their contact list when specified. | A rule or inbound address can keep pointing to a removed forum. Retire the route before deleting the list. |
| HR1 | 1 | Human resources. Promote EmploymentChangePay's shared key to EmploymentChange. | Salary data can exist without the change that controls its visibility. Employment.js 682–701 writes parent then salary in one transaction. |
| HR2 | 9 | Bind attendance days, badges, shifts, advances, claims, leave allocation, request and policy assignment, and checklists to Employment by partyRelationshipId. | A party relationship alone can be unrelated to employment. A shift or claim could refer to nobody on payroll. See Attendance.js 245–248, Expense.js 304 and 1263, Shifts.js 700–717. |
| HR3 | 7 | Enforce employer on leave policy and payroll masters, plus the payroll group's two posting accounts and payee. | An employer's configuration can disappear from its scope or direct liabilities to missing accounts. PayrollConfiguration.js 116, 472, 1324 and 1967–2000 checks these inputs. |
| HR4 | 5 | Bind leave types and the request unit to Enumeration. | Requests and allocations can lose their balance category or the meaning of days versus hours. Leave.js 450–489 validates these choices. |
| HR5 | 9 | Enforce the pay period, eligibility, pay and advance currency, payslip units and kinds. | A run can name a missing period or leave paid amounts and quantities uninterpretable. Keep independently calculated draft results separate. |
| HR6 | 7 | Bind termination reasons and types, letter kind, tax form, tax classification, adjustment service and payroll phase. | A change can lose its termination reason or a deduction can name a nonexistent calculation. Employment.taxFormId follows Employee and EmplPosition to DbForm.formId. |
| HR7 | 3 | Enforce employer on attendance import headers, job openings and checklist templates. | The input batch or hiring configuration could lose its organization. Bad import lines still need to be storable. |
| MK1 | 4 | Marketing. Bind automation channel and consent purpose, plus vocabulary channel and offered enumeration. | A channel or consent check can select an unknown policy. Leave free-form UTM codes alone. |
| OT1 | 1 | Budget. Bind the subperiod type. | A budget could have no usable calendar subdivision. Leave independently written BudgetCommitment alone. |
| PR1 | 6 | Product. Enforce catalog and pricing defaults for units, currency, product type, purpose and price list. | New products or quotes can inherit missing defaults. PriceLists.js 497–513 reads these masters. |
| PR2 | 9 | Bind list purpose, currency, store, agreement and its optional item, plus list and rule geography and classification. | A price may silently miss its audience or contract. The header key still applies without an item. See PriceLists.js 105–139. |
| PR3 | 6 | Bind the product, category, feature, base list, base price type and quantity unit of a rule. | A matching rule can lose its selector or base price. PriceLists.js 303–351 also checks the type and applicability. |
| PR4 | 6 | Bind BOM role and substitution rule, plus standard cost component type, input product and units. | An estimate cannot tell consumption from a by-product or price a missing input. See Boms.js 247–260 and InventoryAndQuality.xml. |
| PR5 | 4 | Bind inspection units, production stage and sample basis. | A reading can no longer be compared to its limit or a template applied at the correct stage. |
| PR6 | 7 | Product and facility. Enforce asset capacity, association and count units, asset status, reorder method, ABC class and identifier type. | A count or replenishment rule can interpret a quantity or identifier incorrectly. WarehousePolicy.js 599–604 validates the two ProductFacility codes. |
| PR7 | 5 | Bind subscription retention units, renewal currency and both customs options. | Expiry, renewal prices or customs declarations can depend on missing values. |
| PR8 | 1 | Bind the optional product of ProductFeatureIactn. | A feature interaction can silently refer to a removed product. |
| PR9 | 6 | Bind vendor, customer and agreement/item of ProductPrice, pool owner and meter definition. | A price can lose its trading party or contract, a pool its owner, or a reading its meter. Preserve general prices with no customer. |
| PU1 | 3 | Public sites. Bind pages, navigation and redirects to PublicSiteApp by site and mount. | An existing mount on another site must not satisfy a broken local link. Move or retire dependents before removing a mount. |
| RC1 | 1 | Record. Bind contentEnumTypeId to EnumerationType. | A host can offer attachments with no usable content type list. Seed the type before its RecordLinkType. |
| RQ1 | 4 | Request. Bind queue assignment rule and SLA policy, and type and policy workflow to StatusFlow. | Missing defaults can leave cases unassigned, without a clock, or on the fallback workflow. See SupportCases.js 337–379. |
| RQ2 | 3 | Bind saved reply status, resolution and assignee. | Applying a saved action may fail after the reply is selected. SavedReplies.js 196–251 evaluates its transition. |
| RQ3 | 6 | Enforce policy and channel choices for unknown senders, generated messages, request type and reopening. | Incoming requests can follow the wrong intake path or fail to restart an SLA. |
| RQ4 | 2 | Bind the units on request items and requirement supply. | Demand and supply may use quantities with no common interpretation. |
| RQ5 | 8 | Bind assignment members, teams, fallback parties and the route's site or forum. | A named pool can lose its eligible people or a route its destination. Assignment.js 268–270 and 708–728 distinguishes an empty pool from a named list. |
| SH1 | 2 | Shipment. Bind outbound and return gateway amount units. | Quoted and refunded freight can lose their currency. Keep gateway request history independent. |
| SM1 | 1 | Smithy. Bind import item status to StatusItem. | An unknown checkpoint may repeat a completed import. Collaboration.xml seeds the Smm statuses. |
| SM2 | 10 | Bind site creation policies, group and repository roles, visibility, agreement rules and merge agreement state. | Access and contribution checks can encounter unknown policy values. The evaluator must still enforce inheritance. |
| WK1 | 3 | Work. Bind step and response measurement units and response kind. | A check can record a value its step cannot interpret. |
| WK2 | 9 | Bind production loss and output units, loss reason, gate stage, sample rules, gate source, substitution and rate component. | Quantity, costing or quality decisions can lose their basis. See ProductionQuality.js 223–227 and ProductionQuantities.js 387. |
| WK3 | 5 | Bind event communication channel and purpose, managed purpose, sending profile and ticket type. | Attendance can lose its ticket type or a notice its sending policy. |
| WK4 | 8 | Bind maintenance threshold currency, process applicability, work status flow and shipping method, and project settlement term. | Equipment can select an unusable procedure or work can lose billing, shipping or transition defaults. |

### Framework

| ID | Count | Package and decision | What can go wrong without it |
|---|---:|---|---|
| AG1 | 5 | Agent. Bind engine, creation and title sources, per-user notification choice and MCP approval mode. | A thread can lose its execution or notification policy, or a tool its approval choice. Keep the extension's fields and relationships together. See AgentCodeTypeData.xml and thread.rs 212–302. |
| CA1 | 3 | Call. Bind transfer kind, target type and status. | A transfer may never reach a recognized terminal state. VoiceEntities.xml 800–829 and CallTransfers.js 235–257 use the same seeded values. The target itself varies by kind. |
| CA2 | 6 | Bind three IVR destination types, queue fallback type, phone routing choice and call-link sharing mode. | Calls may have no valid fallback or inherit an unknown sharing mode. |
| CH1 | 1 | Chat. Bind the member's filter to Enumeration. | A hidden room can fall outside the spam and blocked views. ChatEntities.xml 148–164 already indexes the field. |
| SV1 | 3 | Server. Bind instance and kind secret types to VaultItemType and allowed handlers to SystemMessageType. | Provisioning can ask for an undefined secret shape or an administrator see a handler for a missing message type. Check optional component seed ordering. |

## Existing keys to relax

| ID | Count | Proposed change and consequence |
|---|---:|---|
| AU1 | 29 | Change the specific actor references in the field list to `one-nofk`. Keep the recorded ID even when a user disappears or has no local account. Losing the account must not erase a historic receipt, transaction, assignment decision, link or configuration revision. |
| LG1 | 5 | Remove the database dependency from DatabaseAudit to its actor and action, ArtifactAuthzFailure to its two enumerations and UserLoginHistory to its login purpose. A failed or historic operation must remain recordable even when its subject or code is missing. Remove those exact five resolved entries from each lint baseline after implementation. |

**Tradeoff.** Relaxing a key permits an unresolvable ID and removes its generated index if nothing else needs it.
Keep actor authorization at write time. Retain the separate keys for ownership, membership, operation principals
and accountable sign-offs. For example, FinancialAccountServices.xml 379 records the performer, while
RecordContentVerification names the required verifier. Review actor lookups before losing an index. No specific
production deletion failure is claimed for AU1.

### Existing differences to keep

| Target | Current one / one-nofk | Decision |
|---|---:|---|
| UserAccount | 103 / 249 | Relax 29 provenance keys and the audit user in LG1. Keep local account ownership and credentials enforced. UserAuthcFactor and UserGroupMember explicitly allow external identities. |
| Party | 477 / 114 | Add or promote 18 direct participants, owners and selectors. Keep copied invoice, return and payment scope, actor history and optional app links soft. |
| Enumeration | 717 / 67 | Add or promote 77 vocabulary references. Relax four log references. Preferences can carry arbitrary keys and PartySetting can hold plain text. A suffix alone cannot justify an FK. |
| Uom | 134 / 11 | Add or promote 29 measures and currencies. Keep imported raw values and copied facts on independent runs navigable without enforcement. |
| StatusItem | 246 / 7 | Add four, including the two actionable states on CallTransfer and SavedReplyAction and the Smithy checkpoint. PhysicalInventoryCount.assetStatusId is the fourth. CaseSlaEvent.statusId records a prior case state and AgentCodeEffect.statusId belongs to an outbox. Give those two lint suggestions `one-nofk`. |

**Log exceptions.** Of 13 known log boundary violations, retain eight for this pass. Six point to Visit from
Payment, TrackingCodeVisit, OrderHeader, ReturnHeader, Request and SystemMessage. The
[Visit purge](../../runtime/components/base/framework/service/org/moqui/impl/ServerServices.xml#L95)
discovers reverse relationships and relies on the key if a reference arrives between reading and deleting.
A new reverse relationship, even without an FK, can also extend retention. The other two tie ServiceJobRun to
ServiceJob and ServiceJobRunLock to the running job. Keep the active lock protected and address any change to
job history retention together with the scheduler. For the scheduler, see ServiceEntities.xml 131–168. No current `one` crosses the content boundary.

**Avoid redundant keys.** ShipmentPackageContent already names ShipmentPackage and ShipmentItem through
complete composite keys. Its direct shipment and product links are useful for navigation. Keep those soft.
A previous version or a pointer back to a preparation is also different from the owning link. Keep enforced
financial reversals where the counterpart is part of the accounting fact. The Java ledger importer fills those
reciprocal keys in a later pass.

**Independent writes and deletes.** EdiControlSequence's parties are part of its unique match, but the first row is
made in an independent transaction (X12.js 1095–1105). A refused budget stop, a kiosk refusal and message delivery
can be committed separately too. Avoid enforcing their links to caller-held rows. The approval model explicitly
allows other components to remove parties and enumerations (ApprovalEntities.xml 109). EmailRuleAction,
EmailRuleCondition and EmailRuleUse allow cleanup paths outside the normal child-first delete
(BasicEntities.xml 1397–1426). Do not promote these based on ID names or ordinary save paths alone.

## Relationship defects independent of database enforcement

[Lookup takes the first matching name or alias](../../crates/moqui-db/src/model/mod.rs#L362).
[Omitting the key map](../../crates/moqui-db/src/model/mod.rs#L1610) uses the target's PK name on both sides.
The following problems can therefore pass entity lint. Preserve the existing first lookup when giving the
second a distinct name. Check callers of both full names and short aliases, including reverse lookups. N2 and N3 each cover two collisions.

| ID | Source and evidence | Proposed correction | Risk |
|---|---|---|---|
| M1 | [PaymentApplication](../../runtime/components/addon/mr-mantle/entity/account/PaymentEntities.xml#L350) | Remove the stale InvoiceItem navigation. It maps invoiceItemSeqId, which this entity does not have. Keep its Invoice key. Add the two-column `one-nofk` navigation on [FinancialAccountTrans](../../runtime/components/addon/mr-mantle/entity/account/BillingAndFinancialEntities.xml#L277), which has both fields. | High. An invoice ID alone cannot select an item. |
| M2 | [DeployedComponent](../../runtime/components/base/framework/entity/ServerEntities.xml#L143) | Set `gitRepositoryId → repositoryId` explicitly on the existing GitRepository relationship. Keep it soft. | High. The implicit source field repositoryId does not exist. |
| N1 | PartyEntities.xml 440–447, UserLifecycleOperation | Two untitled Party relationships use different keys. Keep organization lookup stable and give partyId its own title and alias. | High. A lookup for the person can return the organization. |
| N2 | ShipmentEntities.xml 572 onward, ShipmentRouteSegment | Origin and Destination each name both postal and telecom ContactMech. Keep the four aliases and distinguish the two telecom titles. | Medium. Two ambiguous full names can resolve to postal addresses. |
| N3 | OrderEntities.xml 466 and 590 plus OrderScopeEntities.xml 91 and 118 | OrderItemParty and OrderPartParty both reuse `organization` for Organization by partyId and Party by organizationPartyId. Give the scope link a distinct alias. | High. Reading the participant as the order's organization can produce the wrong scope. |
| N4 | StoreEntities.xml 553, ProductStoreWikiContent | Separate the content and space type aliases, both currently `type`. | Medium. A lookup can return the other vocabulary. |
| N5 | ServiceEntities.xml 497, SystemMessageEnumMap | Keep `remote` on SystemMessageRemote. Name the Enumeration alias separately. | Medium. The lookup can return a remote instead of a code. |

## What to do with the remaining IDs

The 1,320 unlinked IDs break down into 155 FK proposals, one existing map to repair (M2), 103 fields
screened as codes or without a direct modeled target, 1,030 possible navigation fields and 31 holds below.
The navigation count is a screening result, **not a quota**. Only add a relationship after confirming a unique
target and complete key. The review did not establish a target for every possible navigation field.
A `one-nofk` can be added after 0.1.0. Avoid speculative constraints before the freeze.

- **No direct relationship.** Preserve entity-name and record-ID pairs, generic method and line references,
  location aisle and bin labels, external codes, retired GlReconciliation and absent billing account, fraud
  evidence and product parameter set targets. ReceiptRevisionId groups rows in ExpenseReceipts.js 102–127.
  ProductionCostEvent.invoiceMatchLineSeqId can be `_NA_` and lacks invoiceMatchId.
- **Navigation.** Use both keys for EdiDocument's group and acknowledged group. Use invoiceId plus invoiceItemSeqId
  for a real invoice line. Keep raw import rows, actor IDs, prior rows and copied references soft. A work effort
  can have many extensions with the same PK, so a matching field name alone cannot select the entity.
- **Guard optional components.** A framework entity must still load on the seven-component runtime.
  Define optional links from the component supplying the target, using an extension where appropriate.
  Ensure that cross-content links cannot generate joins across databases.

### Holds with no schema changes proposed

| Reason | Fields or entities to leave alone | Evidence needed to reconsider |
|---|---|---|
| Retention (8) | AgentPresenterSession.callVisitId and contentVisitId, plus visitId on DatabaseAudit, MarketingTrackingEvent, SecretAccessLog, DelegatedSession, WebPushSubscription and TerminalSession | Decide which sources should prevent Visit purge before exposing new reverse links. |
| Optional targets (7) | EmailAccount.ownerPartyId, ResourceShare.partyId, DeviceCredential.facilityId, clientId and siteId on both DelegatedSession and SsoHandoff | Verify the installing component and whether the ID refers to a local record or an external client or site. |
| No seeded vocabulary (2) | ClientPairingCode.kindEnumId and accessEnumId | EdgeEntities.xml says no writer exists yet. Settle the values and seed them with the first writer. |
| Runtime and integration identity (14) | ChatBridge.deviceInstallId, instanceId on DatabaseAudit, DatabaseJob and EtlRun, ForumImportRun.stageRunId, ForumMailSettings.templateId, SupplierPortalResponse.operationId, AlertNotification.contactId and groupId, AlertRecipientDelivery.groupId, ReportRecipientDelivery.attemptId, VaultDelivery.senderId, VaultRecoveryKey.instanceId, DeployedComponentAttestation.deploymentId | Confirm the producer, local key and retention contract. For now these should not enforce a local target. |

## Index cost and checks after approval

Following [the index rule](../../crates/moqui-db/src/sql/statement.rs#L1036), 21 proposed foreign keys reuse
a primary key, a qualifying declared index or a longer FK prefix. The other 166 would get automatic indexes.
Of the 34 relaxations, 33 lose an automatic index. The new WarehousePolicy location keys also cover the old
standalone facility index. That gives an estimated **net increase of 132 automatic indexes** on a fresh
schema. This estimate counts field sequences, not live catalog objects or bytes. No manual FK-only indexes,
cascades or changes to nullability are proposed.

1. After approval, apply each group in its owning repository. Reconfirm parent lifetime and seed order before
   enforcing it. If a writer accepts a placeholder or a valid delete would break, report the exception instead
   of fabricating a parent. Check lookups for both roles after each alias repair.
2. Add the rules above to [Practices-App-Dev](../../docs/dev/Practices-App-Dev.md#indexes). Check the five log
   baseline removals individually. Rerun both entity lint commands and affected package specs, then
   `./moq test-framework` and `./moq test-apps`.
3. Load every data file into fresh, isolated PostgreSQL and MySQL databases. Examine individual load and DDL errors
   even after a successful exit. Compare actual constraints and index prefixes to the field list. Exercise a
   nonexistent parent, permitted null, wrong facility, parent deletion and retained audit row.
4. Run the authorized [targeted import checks](../../docs/Build-Test.md#L1397), including `clean_import_restart`
   and applicable `import_evidence::` steps. Prepare the disposable Java fixture first and move it aside before
   the steps that reuse its directory. Verify [prices after parties and agreements](data-model-review/import/README.md#L275),
   product meters before asset links, payroll services before pay details and units before shipment costs.
   Include focused fixtures for changed keys without examples. Record skips separately, including any check
   requiring a prior release. No populated Java rehearsal, broad acceptance run or independent MySQL audit.
