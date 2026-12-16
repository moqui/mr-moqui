# Data model review: party and communication

The domain read of `mantle.party`, `mantle.party.agreement`, `mantle.party.communication`, `mantle.party.contact`,
`mantle.party.supplier` and `mantle.party.time` for [Data-Model-Review](../Data-Model-Review.md), in the form of
[README](README.md). Read on 2026-12-12; nothing in the model was changed.

Paths are relative to `runtime/components/addon/` unless they start with `crates/` or `runtime/`. `CommSvc` is
`mr-mantle/service/mantle/party/CommunicationServices.xml`, `ContactSvc` is
`mr-mantle/service/mantle/party/ContactServices.xml`, `PartyEnt` is `mr-mantle/entity/party/PartyEntities.xml` and
`CommEnt` is `mr-mantle/entity/party/CommunicationEntities.xml`. The domain has 89 entities, all defined in
`mr-mantle/entity/party/*.xml`.

## 1. Summary

- Preserve contact, classification and book periods. Only the point link is a current-state candidate.
- Changed: `SupplierScorecardCriterion` is a dated settings row, not an association; it and `SupplierScorecardPolicy`
  get sequenced ids. Five more unused legacy entities found beside the two listed, which are confirmed.
- Content: `AgreementContent` and `CommunicationEventContent` merge; `PartyContent` stays (typed slots). The registry
  needs one new rule and two per-type facts now in code maps; merged ids collide, so the ETL makes new ones.
- Notes: `PartyNote` becomes a Comment event linked by `CommunicationEventParty`, not `CommunicationEventRecord`.
  The event has no internal flag, and the party search document indexes note text.
- Largest work: `PartyContactMech` (53 service and 80 test files name it, 8 service files write it), the
  `MessageDelivery` renames (21 and 25), the notes conversion (7 and 7 screens).

## 2. Keys

### Dated associations (Q1)

| Entity | Key now | Business match | Target key or treatment | Evidence |
|---|---|---|---|---|
| `PartyContactMech` (legacy) | `[partyId, contactMechId, contactMechPurposeId, fromDate]` | `[partyId, contactMechId, contactMechPurposeId]` | `partyContactMechId` | An address, number or other mechanism is immutable: an update makes a new `ContactMech` with `replacesContactMechId`, expires the association and creates one for the new id (`ContactSvc:840-869`, `:1127-1153`, `:1366-1388`), so the natural key changes with the address. No data file has two rows for one key (the 71 rows of the components' `data/` that give all three ids; 16 nested rows not checked). The one test of remove and restore restores the same row (`mr-mantle/test/facility/ContactAndFacilityServices.spec.js:157-169`). |
| `PartyClassificationAppl` (legacy) | `[partyId, partyClassificationId, fromDate]` | `[partyId, partyClassificationId]` | `partyClassificationApplId` | Written only by `set#` and `remove#PartyClassification` (`mr-mantle/service/mantle/party/PartyServices.xml:1400-1433`) and the party merge. No data file has two periods (5 rows); the two specs that set and remove a class (`mr-mantle/test/party/PartyServices.spec.js:82-85`, `CrmMiscServices.spec.js:110`) were not read for a second set. One reader takes a date: see the note below. |
| `PartyGeoPoint` (legacy) | `[partyId, geoPointId, fromDate]` | `[partyId, geoPointId]` | Candidate pair | One writer (`mr-mantle/service/mantle/other/MapPlaces.js:479-486`): a new point is a new `GeoPoint`, so the key changes with it. |
| `ContactBookParty` (new) | `[contactBookId, partyId, fromDate]` | `[contactBookId, partyId]` | `contactBookPartyId` | The add service already works around the date key: a row removed in the same millisecond "has this key: open it again" (`mr-mantle/service/mantle/party/ContactBookServices.xml:445-451`). `davName` and `davUid` are facts of the membership, lost today when a party is removed and added again. |
| `SupplierScorecardCriterion` (new) | `[organizationPartyId, metricEnumId, fromDate]` | not an association | A dated settings row: see the next table | `store#Criterion` ends the row in effect and starts the next, and the history is read (`mr-mantle/service/mantle/party/SupplierScorecards.js:300-323`). |

Already under a sequenced id with the dates as fields, and unchanged: `PartyRelationship`, `ContactBookShare`,
`SupplierProfile`, `SupplierScorecardAction`, `SupplierRisk`, `PartyBadge`, `MessageSuppression`.
`ContactBookGroupParty [contactBookGroupId, partyId]` deletes on removal. Check for scheduling, sync and
historical references before keeping a single current row. Otherwise keep periods under sequenced ids.

On a return create a new period. For a correction supply the id. Lock the business scope before checking
exclusive intervals. Check for overlapping imported links rather than choosing a winner. These are the writers:

| Entity | Service | Path and line | When a second row is made |
|---|---|---|---|
| `PartyContactMech` | `store#PartyContactMech` | `ContactSvc:1426-1438` | A purpose removed and added again; and `expireOld` with the same purpose, which expires the row and creates it again in one call. |
| | `findOrCreate#PartyPostalAddress`, `#PartyTelecomNumber`, `#PartyEmailAddress` | `ContactSvc:941-945`, `:1179-1183`, `:1253-1257` | The address has the purpose only on an expired row. |
| | party merge | `mr-mantle/service/mantle/party/DuplicateServices.xml:898`, `:912`, `:927` | The surviving party had the same mechanism and purpose before. |
| | checkout billing email | `mr-mantle/service/mantle/order/ShopCheckout.js:1388-1403` | `EmailBilling` was ended on that address before. |
| `PartyClassificationAppl` | `set#PartyClassification` | `mr-mantle/service/mantle/party/PartyServices.xml:1417` | A class set again after another of its type replaced it. |
| `ContactBookParty` | `add#ContactBookParties` | `mr-mantle/service/mantle/party/ContactBookServices.xml:453` | Every add after a remove. |
| | party merge | `mr-mantle/service/mantle/party/DuplicateServices.xml:1125-1140` | Moves every row of the merged party, ended ones too. |

**The merge loses rows once the key is an id.** `DuplicateServices.xml` moves a row in three ways, and each tests the
copy's key: `copyToParty` (`:950-955`), `moveKeyed` (`:1085-1101`) and the contact book loop (`:1125-1140`). The copy
has a new `partyId` and, under an id, the original's key. So the test finds the original, nothing is created, and the
last two then delete it. `copyToParty` leaves the row on the merged party.

| Entity | Moved by | With an id |
|---|---|---|
| `ContactBookParty`, `WorkEffortParty`, `RequestParty` | The loop, `moveKeyed` | Deleted with no copy |
| `PartyClassificationAppl`, `PartyIdentification` | `copyToParty` | Left on the merged party |
| `PartyContactMech` | Its own three steps (`:898`, `:912`, `:927`) | Read each before the change |
| `PartyContent`, and party files once in `RecordContent` | `moveAll`, by field | `PartyContent` moves. `RecordContent` needs a step by `recordEntityName` and `recordId`, with the generic links at the end of the service. |

Set the party on the row and update it, after a check of overlap with the surviving party's rows on the business match.
Nothing else changes the party of a period. Do it in the same change as each
key, with a test that merges two parties with rows in all of these.

The reference check in `delete#Contact` (`ContactBookServices.xml:1150-1218`) is another list: what it finds decides
whether a contact is removed or only disabled. Add every new reference to a party there, `RecordContent` among its
generic record links.

Callers that pass `fromDate` only because it is in the key, and switch to the period id: `undelete#PartyContactMech`
(`ContactSvc:1466-1479`) with its two screens (`mr-marble/screen/SimpleScreens/Party/EditParty/ExpiredPostal.xml:20`,
`ExpiredContactOther.xml:20`); `mr-mantle/service/mantle/humanres/Employees.js:598-604`;
`mr-mantle/service/mantle/party/ShopCustomer.js:666-672`; `PartyServices.xml:1413`, `:1429`; `MapPlaces.js:480-485`.
CardDAV deletes currently recover the book from `contactBookId::partyId::fromDate` after deletion
(`party/ContactDavServices.xml:699–723`). Supply the book and party on the deletion event, map old document ids
and rebuild the sync projection (`data/15-seed-initial/ContactSync.xml:15`). Test deletion followed by re-addition.

`MarketingSegments.js` takes an as-of date. More decisively, `order/SalesQuoteTemplates.js:461–478,520–529`
passes the pricing date to `product/PriceServices.xml:671–686`. A $100 quote with a $10 preferred discount
must price at $90, $100 and $90 across preferred, standard and preferred periods even after the second change.
Keep the consent check for conflicting current rows (`party/ConsentServices.xml:199–202`).
`PartyGeoPoint` may use the pair if the source confirms map saves always create a new point
(`other/MapPlaces.js:479–486,876–889`). Otherwise use a period id.

### Dated settings rows and events keyed by their time

| Entity | Key now | Sequenced id | What refers to the row by its date |
|---|---|---|---|
| `SupplierScorecardPolicy` (new) | `[organizationPartyId, fromDate]` | `supplierScorecardPolicyId` | `SupplierScorecard.policyFromDate` (`SupplierScorecards.js:834`); the update that ends a row (`:276`); `expectedFromDate` as the stale check (`:244-254`). `SupplierScorecard` gains `supplierScorecardPolicyId`. |
| `SupplierScorecardCriterion` (new) | `[organizationPartyId, metricEnumId, fromDate]` | `supplierScorecardCriterionId` | `SupplierScorecardMeasure.criterionFromDate` (`SupplierScorecards.js:740`); the update that ends a row (`:321`). The measure gains `supplierScorecardCriterionId`. |
| `PartyNote` (legacy) | `[partyId, noteDate]` | leaves the model (Q3) | Update and delete by `noteDate` (`mr-mantle/service/mantle/party/PartyNotes.js:100-129`), which also avoids a taken millisecond by hand (`:112`); `mr-boss/service/ironstone/commons/ContactServices.xml:918`. |
| `PartyBadgeScan` (legacy) | `[partyBadgeId, scanDate]` | `partyBadgeScanId` | The scan is updated by its date after the time entry is made (`PartyServices.xml:1555`, `:1563`). |
| `PartyDimension` (legacy) | `[partyId, uomDimensionTypeId, dimensionDate]` | `partyDimensionId` | Nothing. Read by `MarketingSegments.js:758`; written by no service (section 5). |

### A match dimension or a type in the key (K2)

| Entity | Key | One row per value a rule of the business? | Proposed |
|---|---|---|---|
| `PartyIdentification` (legacy) | `[partyId, partyIdTypeEnumId]` | No. The definition itself says so: "FUTURE? support multiple/history of IDs; single sequenced PK" (`PartyEnt:1220`). It has `expireDate` and `issuedBy`, so a renewed document is a second row. | `partyIdentificationId`, an index on `[partyId, partyIdTypeEnumId]`. 12 service files, 1 screen, 13 tests name it. |
| `PartySetting`, `PartyRelationshipSetting` | `[owner, partySettingTypeId]` | Yes: one value per setting. | Keep. |
| `PartyRole`, `AgreementParty`, `AgreementItemParty`, `CommunicationEventParty` | `[..., partyId, roleTypeId]` | Yes: a role is held or not. | Keep. |
| `CommunicationEventPurpose` | `[communicationEventId, purposeEnumId]` | Yes. | Keep. |
| `MessageDeliveryReceipt` (new) | `[deliveryId, receiptEnumId]` | Yes: "once per kind" is how a report read twice changes nothing (`PartyEnt:715-717`). | Keep; `deliveryId` renamed below. |
| `SupplierScorecardMeasure` (new) | `[supplierScorecardId, metricEnumId]` | Yes: one measure per metric of an evaluation. | Keep. |
| `PartySettingTypeRole`, `RoleGroupMember`, `EmplPositionClassPtyClsTp` | two ids | Yes. | Keep. |

Built (December 15): `PartyIdentification [partyIdentificationId]` with `PARTY_ID_TYPE [partyId, partyIdTypeEnumId]`; the
type is create-only and only the party merge moves a row (with its id). A reader of the identifier of a type (payroll,
tax forms) takes the open or latest expiring row; `EmploymentFromDetail` no longer joins it. Accounting's
`store#CustomerIdentification` and Marble's Edit Party change and remove a row by its id, its type and tax check read from
the stored row; a second identifier of a type is another row. The REST id is `partyIdentificationId`, its change and
removal through `PartyServices.update#`/`delete#PartyIdentification`, which read the stored party. Java's rows import with
`java-identifications`.

### Key names shared with an unrelated entity (K3)

All new entities, so the renames cost nothing in the ETL.

| Entity | Key now | Shared with | New name |
|---|---|---|---|
| `MessageDelivery` (and `Attempt`, `Receipt`, `Report.deliveryId`) | `deliveryId` | seven others, one the legacy `mantle.shipment.carrier.Delivery` | `messageDeliveryId` |
| `FormInvitation` | `invitationId` | `UserInvitation`, `PublicSiteInvitation` | `formInvitationId` |
| `UserInvitation` | `invitationId` | the same | `userInvitationId` |
| `ContactProjection` | `projectionId` | `CalendarProjection`, `MapProjection` | `contactProjectionId` |

Not shared, but not named for the entity; renamed under the same rule: `FormPublication.publicationId` to
`formPublicationId`, `MessageDeliveryReport.reportId` to `messageDeliveryReportId`, `MessageSuppression.suppressionId`
to `messageSuppressionId`, `MessageSendingProfile.sendingProfileId` to `messageSendingProfileId`,
`ExternalAccessCapability.capabilityId` to `externalAccessCapabilityId`, `ExternalAccessContact.contactGrantId` to
`externalAccessContactId`, `UserLifecycleOperation.operationId` to `userLifecycleOperationId`,
`SupplierScorecardAction.scorecardActionId` to `supplierScorecardActionId`. `RecordLinkType`, `ConfidentialRecordType`
and `FormPurpose` are registries keyed by a code-owned name (K6) and keep their keys.

Built (December 16, K3 batch 4D): every rename of the two lists, with the same-named references that follow the keys:
`MessageDeliveryAttempt`, `MessageDeliveryReceipt` and `MessageDeliveryReport` take `messageDeliveryId` (the receipt
`messageDeliveryReportId`), the delivery and Marketing's `CampaignSend`, `MarketingAutomation` and Work's
`EventRegistrationOffer` take `messageSendingProfileId`, `FormSubmission` and `FormInvitation` take `formPublicationId` and
`formInvitationId` (with People's `PersonTrainingResult` and `PerformanceReviewStep.formInvitationId`, Marketing's
`MarketingLeadCapture.formPublicationId`), `UserLifecycleOperationStep` and People's `ChecklistStep` take
`userLifecycleOperationId`, `SupplierScorecard` takes `supplierScorecardActionId`, and the capability links of
`SupplierPortalResponse`, `SalesQuoteResponse`, `PortalPaymentAttempt` and `SupplierBillSubmission` take
`externalAccessCapabilityId`. Role fields with a prefix keep their names and their key-maps follow (`boundCapabilityId`,
`verificationDeliveryId`); Sales' `acknowledgementDeliveryId` is a service answer, not a field, and keeps its name. Service parameters, JSON answers, screen parameters,
bodyParameters stored in a delivery, the forum's PASS route `mail/deliveries/{deliveryId}/resolution` and the CSV export's
columns keep the old names, mapped at the boundary; the Marketing delivery data document (`BossMarketingDelivery`) and its
reports index the new names. No resource of the REST API holds one of these keys, so R34 changes no path. All new
entities: no Java import set changes. A database made before this change is cleaned and loaded again (R28).

### Extensions (K5)

Already in the form: `GeoPointProvenance [geoPointId]`, `CommunicationEventGitAnchor [communicationEventId]`,
`Organization` and `Person [partyId]`, `PostalAddress` and `TelecomNumber [contactMechId]`. Nothing in the domain needs
a new one:

- `Agreement` gained `agreementRevision`, `revisionDate`, `approvedRevision`, `approvedDate`. Both purchase and sales
  agreements write the revision (`mr-mantle/service/mantle/party/PurchaseAgreements.js:170`,
  `SalesAgreements.js:83-105`), so they are facts of every agreement and stay.
- `AgreementItem.amountCap` and `releaseTolerancePercent` are read only by purchase agreements
  (`PurchaseAgreements.js`); two fields, left where they are.
- `CommunicationEventParty` gained `readDate`, `isFlagged`, `archivedDate`, `snoozedThruDate`: a recipient's own
  state of an internal message (`CommEnt:195-200`), which is what the row is. They stay.

## 3. Merges

### Content (M1, Q2)

| Entity | Fields beyond the shared set | Decision | What refers to it |
|---|---|---|---|
| `AgreementContent` (legacy) | none | Merges (ETL) | `Agreement`'s `many` relationship; `contentEntities` (`CommSvc:2313`); `create#`, `update#AgreementContent`, `save#AgreementContentFile` (`mr-mantle/service/mantle/party/AgreementServices.xml:25-81`); `PurchaseAgreements.js:34`, `SalesAgreements.js:32`; `mr-boss/service/ironstone/shared/RecordFilesServices.xml:47`; 3 screens. No foreign key to `agreementContentId`. |
| `CommunicationEventContent` (legacy) | `sequenceNum` (in the proposed set) | Merges (ETL) | `CommunicationEvent.contents` relationship and master detail (`CommEnt:84`, `:156`); `contentEntities` (`CommSvc:2316`); the visibility rule (`CommSvc:2720`); services at `CommSvc:5125-5208`; `mr-boss/service/ironstone/comms/InboxServices.xml`, `ComposeServices.xml`, `shared/ChatterServices.xml`. No foreign key to its id. |
| `PartyContent` (legacy) | `viewedDate`, `partyIdTypeEnumId`, `originalPartyContentId` | Stays | See below. |
| `MessageTemplateContent` (new) | a dated version of a template's subject and body | Stays: not a file of a record | `MessageTemplates.js`. |

`PartyContent` stays, but not because other entities refer to it: nothing has a field for `partyContentId` except
its own `originalPartyContentId`, and no service or screen of MR Moqui reads `originalPartyContentId`, `viewedDate` or
`partyIdTypeEnumId` (searched in every component's services, screens and templates). It stays because most of its rows
are not a record's files but the party's typed slots, one per type, read by type from other domains: logo and face
image, payment signatures, the invoice messages, the constitution (`PartyEnt:1191-1206`;
`mr-mantle/service/mantle/party/ConstitutionServices.xml:213-216`, `ContactDavServices.xml:601-653`). It is also the
party's entry in `contentEntities` (`CommSvc:2320`). Move uploaded files to `RecordContent` (#25), preserving
typed slots in `PartyContent`. Classify by type and flag ambiguous rows for resolution.

**How the files are found today.** Three code maps name every content entity: `contentEntities` in `get#RecordLinkInfo`
(entity, owner key, type field, date field; `CommSvc:2310-2365`), the `services` map of `get#ContentType` (create
service, id field, the enumeration type of its content types;
`mr-boss/service/ironstone/shared/RecordFilesServices.xml:44-70`), and one `save#<X>ContentFile` per entity that
builds the path `<content root>/agreement/<agreementId>/content_<agreementContentId>/<filename>`
(`AgreementServices.xml:66-70`). Twenty content entities are also registered record types of their own
(`CommEnt:440-518`; `mr-mantle/service/mantle/party/RecordLinkTypes.js:43-59`, `:65-66`, `:78`), ruled in code together
with their records (`CommSvc:2718-2956`: about twenty `entityName === X || entityName === XContent` branches). This
domain's two are not registered; `CommunicationEventContent` is ruled with its event all the same (`CommSvc:2720`).

**`RecordContent`, sketched.**

```xml
<entity entity-name="RecordContent" package="mantle.record" cache="never">
    <field name="recordContentId" type="id" is-pk="true"/>
    <field name="recordEntityName" type="text-medium"/><!-- a registered RecordLinkType, the full name -->
    <field name="recordId" type="id"/>
    <field name="organizationPartyId" type="id"/><!-- D1: copied from the record when the row is made -->
    <field name="contentTypeEnumId" type="id"/>
    <field name="contentLocation" type="text-long"/>
    <field name="contentHash" type="text-medium" enable-audit-log="update"/><!-- 12, #53: the SHA-256 of the file's
        bytes, hex, as the file services last wrote it; empty when not recorded -->
    <field name="description" type="text-long"/>
    <field name="contentDate" type="date-time" default="ec.user.nowTimestamp"/>
    <field name="userId" type="id" default="ec.user.userId"/>
    <field name="fromDate" type="date-time"/>
    <field name="thruDate" type="date-time"/>
    <field name="sequenceNum" type="number-integer"/>
    <field name="isImmutable" type="text-indicator"/><!-- Y: kept as issued or approved; the file services refuse a new
        version, a restore and a removal, and contentHash is required -->
    <field name="recordRevision" type="text-medium"/><!-- the record's revision the file was made for, as its domain
        spells it (R4) -->
    <field name="audienceEnumId" type="id"/><!-- R12; empty reads as internal -->
    <relationship type="one" title="RecordAudience" related="moqui.basic.Enumeration">
        <key-map field-name="audienceEnumId" related="enumId"/></relationship>
    <relationship type="one" title="RecordContentType" related="moqui.basic.Enumeration">
        <key-map field-name="contentTypeEnumId" related="enumId"/></relationship>
    <relationship type="one" related="moqui.security.UserAccount"/>
    <relationship type="one-nofk" related="mantle.record.RecordLinkType"/>
    <index name="RECORD_CONTENT_RECORD"><index-field name="recordEntityName"/><index-field name="recordId"/></index>
    <index name="RECORD_CONTENT_ORG"><index-field name="organizationPartyId"/></index>
</entity>
```

Points that need a decision or care:

- `contentLocation` is `text-medium` (255) in all 22 today and holds a full path with the file name. A type cannot
  change later; `text-long` is proposed.
- The 22 entities have 22 id sequences, so their ids collide. The ETL gives each row a new `recordContentId` and keeps
  the old id nowhere but its map. `contentLocation` keeps the old path (the old id is part of it), so no file moves.
  Rows that name an old content row by (entity name, id) are rewritten from the same map: `EntityAuditLog`
  (`changedEntityName`, `pkPrimaryValue`) is the only such table a Java database has.
- The content type enumerations stay one type per record type (`AgreementContentType`, `CommunicationContentType`);
  the relationship title cannot name them all, so the form's drop-down takes the type from the registry.

**What `RecordContent` needs from the registry** (`RecordLinkType`, section "References to any record"):

1. A visibility rule that says "seen as the record its row names". The parent rule has a fixed `parentEntityName`
   per registration (`CommSvc:3028-3040`), and `RecordContent`'s parent entity is a value of the row. Either one more
   code rule in `get#RecordLinkInfo` (`RecordContent` added to `codeRuled`), or a column `parentEntityField` beside
   `parentField`. The second serves a record tag and any later entity of this shape with no code.
2. Two facts per record type that are in the code maps today: the enumeration type of its content types and the path
   segment under the content root. Proposed as columns of `RecordLinkType`: `contentEnumTypeId` and `contentPath`
   (a type with neither takes no files). The three maps and the 22 create and save service pairs then become one pair.
3. The registrations of the content entities that merge become one. The rules that differ by content, not by
   record, stay in code with their domain: a confidential case's files (`CommSvc:2718`), and any content type a
   customer may see.

#### The content hash

**Decision M1, #53.** Retain the exact file versions relied on by business actions for the applicable period.
Keep the association, the version stored and the action's use of that version distinct.

**What happens today.** A content row says nothing about its file's bytes, and these write over a file in place:

- `upload#RecordFileVersion` and `restore#RecordFileVersion`
  (`mr-boss/service/ironstone/shared/RecordFilesServices.xml:781`, `:822`), which change no content row;
- an `update#<X>Content` given a file of the same name (`AgreementServices.xml:39-54` is the pattern);
- a manager of the records drive, in Files or over WebDAV or SFTP (its other members only view).

Storage history can disappear when trash is purged. A precedent for recording the bytes is
`WorkEffortContent.contentChecksum`
(`entity/work/EffortEntities.xml:691`), a SHA-256 taken when an instruction, its draft or a check's evidence is stored.
A published instruction cannot be created without it or change it (`work/OperationTemplates.js`, `guardInstruction`),
a publish skips a draft whose hash is the published one's (`work/MaintenanceProcedures.js:1153`), and the shop floor
screens show it.

**Rules.**

- *Value.* The SHA-256 of the bytes at `contentLocation`, lowercase hex: `ec.resource.digest(location, "sha256")`
  after the write, which reads the file back once. `getContentAddress` does not replace it: for a plain git file it
  gives git's object id, and for a stored blob the id recorded for it, without reading the bytes.
- *Empty means not recorded*: a row from before the field, or a location whose bytes the server does not keep. It is
  never read as "changed".
- *Written by the services only.* The one create and save pair that replaces each merged entity's
  `save#<X>ContentFile` sets it, as does each service that stores a file itself (a PDF it made, a receipt). It is not a
  parameter a caller gives.
- A replacement or restore publishes a new immutable version and updates the working pointer and hash. Keep
  the original version for earlier actions. Bind each use to a version id, role, digest and the relying record.
  Several uses may share bytes, each with its own audience and retention. Release storage only after the last
  protected use ends. See [storage and recovery](Framework-Content.md#file-versions-and-recovery).
- Guard every write path, including drive edits. A verified immutable row requires a digest. On import preserve
  known evidence and distinguish first verification on import from original issuance. Flag unavailable bytes.
  Verify the bytes actually used, including on resend. A stored hash alone cannot detect a bypassing edit.
- *Not a key.* Two records may hold the same file, so no unique index. A search by hash must return only records the
  user may see, since a match says that a record holds the file. A plain index can come later if a use needs one.

**The check.** One service, `verify#RecordContent`: the record is checked visible, the bytes are hashed again, and the
answer is unchanged, changed, missing or not recorded. It reads the whole file, so it runs when asked or before a use
that depends on the file, never for each row of a file list.

**Built (December 15): retention and verification.** An organization sets the years it keeps each kind of evidence
(`EvidenceRetention`, the one form of a dated policy; the kinds are `EvidenceKind` enumerations whose `enumCode` is the
use's purpose); none set means forever (R38). Every Mantle writer of a protected use goes through `record/Evidence.js`
`protect`, which sets `ProtectedContentUse.retainUntilDate` from the row in effect and records the use with its organization
(`EvidenceUse`). `find#ExpiredEvidence` lists the uses past their date; `release#Evidence`, by a holder of `EVIDENCE_ADMIN`,
ends the attachments that held one and releases it (the host refuses before the date); a use a quote's issue or a claim's
submitted receipt keeps as its evidence is not released (`EVIDENCE_HELD`). Nothing is released on its own; a
use the import made has no `EvidenceUse` and is kept. `verify#ImportedEvidence` (R43) needs `EVIDENCE_VERIFY`, is refused
to the user the import recorded on the attachment (a file whose import recorded none needs two verifiers, the second another
user: `EVIDENCE_SECOND_VERIFIER`), checks the observed bytes against the digest the verifier saw, keeps
them as a verified use, marks the attachment `verified` (so it may be reused) and records its proof in
`RecordContentVerification`. A protected read in the host finds the relying record under the caller's authorization first
([storage](Framework-Content.md#file-versions-and-recovery)).

**Where it would be used.**

| Use | Now | With the hash |
|---|---|---|
| Issued and approved documents: the sent invoice and its attachments, a budget's and an agreement's approved PDF | The invoice's rows are guarded, and the agreement's PDF by its type (fault B15, fixed); nothing checks the bytes | Immutable rows with a hash, checked before a kept copy is sent again |
| Approvals (M5) | `recordRevision` does not cover the record's files | The kind's hook includes the hashes of the files the approver relies on, such as a claim's receipts |
| Receipts | Extraction already hashes bytes on read (B14). | Keep the read-time check, key extracted text by actual digest and bind the reviewed receipt to its line. |
| Invoice attachments and payment evidence | The sender's review is compared by a hash made for it (`account/InvoiceAttachments.js:83`, `account/PaymentLifecycle.js:339`) | `contentHash` in that comparison, of the bytes as read then |
| A record's Files panel | Versions, no hash | The hash in a file's details, and a Verify action |
| Trash and copies | `restore#RecordFile`, `add#RecordFilesFromDrive` | The restored or copied bytes confirmed |

**Values that must not be copied into it.** Several results and paths are named `contentHash` today and are not a
file's SHA-256: the two in the table hash the file's base64 text; the invoice send, purchase orders, sourcing and order
confirmations hash the print's HTML with `singleUseCodeHash` (`account/InvoiceServices.xml:4301`,
`order/PurchaseOrderDocuments.js:207`, `order/OrderConfirmations.js:163`, `order/Sourcing.js:602`). The print's hash
decides whether a new PDF is made and should be named for that (`printHash`).

**The content entities that stay.** `WorkEffortContent.contentChecksum` takes the name (a field the port added, so no
ETL). `OrderContent` gets the field, since it holds purchase orders, confirmations and quotes as sent. Its entity rule
uses a commercial revision (`entity/Order.eecas.xml:25–30`). Exclude unrelated attachments and issued
outputs from that revision. Recheck only the evidence a requirement uses. `PartyContent`,
`ProductContent`, `ProductCategoryContent` and `ShipmentContent` can gain it when something needs it, a change
[section 2](../Data-Model-Review.md#2-the-rule-to-hold-after-010) calls safe.

**On import** distinguish a trusted source digest from one first observed during migration. Record the
observation date for available bytes. Flag missing or mismatched evidence and prevent unverified reuse.

#### The record tag

A record tag needs less: a registered type, the record checked visible on write, and the tag's own organization.
Use `recordTagId` for each dated assignment, matching on record type, id and tag, with an index on
`tagId`. `ContactBookGroup` with `ContactBookGroupParty` (a label inside one book, synced with the book) and
`CommunicationEventPartyLabel` (one party's `EmailLabel` on a message) are tags scoped to their owner and stay.
Built (December 15): tagging is a change of the record, so a user tags only a record its registration's edit rule lets them
change: `RecordLinkType.editService`, a service implementing `mantle.record.RecordServices.check#RecordEditable`
(`canChange`). A request's is `SupportCaseServices.check#CaseEditable`, a support case its editor may change
(`SupportCases` `checkChange`); a request that is no case, and a type whose registration names none, are refused
(`TAG_EDIT_DENIED`).

### Notes (M2, Q3)

| | `PartyNote` (legacy) | A note as a communication event |
|---|---|---|
| Written by | `create#`, `update#`, `delete#PartyNote` (`PartyServices.xml:1348-1368`, `PartyNotes.js:100-129`); `mr-boss/service/ironstone/commons/ContactServices.xml:906-926`; the party merge (`DuplicateServices.xml:1015-1016`); demo data | `log#RecordNote` (`CommSvc:4141-4202`): `create#Message` with type `Comment`, contact mechanism type `CmtWebForm`, status `CeSent`, then `link#CommunicationEventRecord` |
| Read by | `mr-marble/screen/SimpleScreens/Party/EditParty.xml:943`, `Order/OrderDetail.xml:778`, `Shipment/ShipmentDetail.xml:1016` (the customer's notes on an order and a shipment); `mr-boss/template/ContactRecord.xml:802`; the timeline (`CommSvc:3916-3928`); the `MantleParty` search document (`mr-mantle/data/15-seed-initial/Documents.xml:82-85`) | the timeline (`CommSvc:3732-3915`); followers and mentions (`CommSvc:4490-4620`) |
| Author | `userId` | `fromPartyId` (the user's party); the timeline has no `authorUserId` for an event (`CommSvc:3905`) |
| Change and delete | author or `RECORD_NOTE_ADMIN` (`PartyServices.xml:1369`) | author changes; author or ADMIN deletes, not while it has replies (`CommSvc:4204-4281`); `editedDate` set |

How a Comment is filed on a record depends on the record type (`link#CommunicationEventRecord`, `CommSvc:3273-3365`):
the record's own join for an order, request, work effort or wiki page (`CommSvc:2286-2290`); for a party the event's
from or to party, else a `CommunicationEventParty` row with role `_NA_` (`CommSvc:3338-3347`); for any other record a
`CommunicationEventRecord`. So of the six legacy note entities only `FacilityNote` and `MarketingCampaignNote` convert
to `CommunicationEventRecord` rows.

What the conversion of a `PartyNote` row carries:

| Note field | Goes to | Remark |
|---|---|---|
| `partyId` | `CommunicationEventParty [communicationEventId, partyId, roleTypeId _NA_]` | As `link#CommunicationEventRecord` does for a party. |
| `noteDate` | `CommunicationEvent.entryDate` | The timeline's date of the entry. |
| `noteText` | `body`, `contentType` `text/plain` | |
| `userId` | `fromPartyId`, the user's party | A note whose user has no party, or no user, has no author: the event allows an empty `fromPartyId`, and then nobody but ADMIN can delete it. |
| `internalNote` | `audienceEnumId` | Default missing or uncertain visibility to internal. Preserve explicit external audiences, including drop-ship supplier access (`order/DropShip.js:302`). |
| fixed | `communicationEventTypeId` `Comment`, `contactMechTypeEnumId` `CmtWebForm`, `statusId` `CeSent` | As `log#RecordNote` writes (`CommSvc:4179`). |

Update note consumers together.

- Index party note events through `CommunicationEventParty` (#42, `Documents.xml:82-85`). Restrict the source
  to linked notes and enforce visibility on results and snippets. Check that unrelated correspondence and
  internal text cannot appear in an external search.
- The legacy screens above read `PartyNote` directly, three of them outside the party screens, to show a customer's
  notes beside an order or shipment. They move to the timeline service or to a find of Comment events for the party.

`noteEntities` (`CommSvc:2300-2305`) and the notes source of the timeline (`CommSvc:3916-3928`) go when the six are
gone.

### References to any record (M3)

**How the registry works.** `RecordLinkType [recordEntityName]` (cached; `CommEnt:413-518`) is the list of entities the
record services accept. `get#RecordLinkInfo` (`CommSvc:2111-3094`) refuses any entity without a row that is not
disabled (`CommSvc:2389-2394`) and any entity whose key is not one field (`:2395-2400`), then decides whether the
current user sees the record, in this order (`CommSvc:3017-3060`):

1. A type the service rules in its own code (`RecordLinkTypes.js:7-82`, 74 names) is ruled there, and a registration
   that names a rule for one of them is ignored and logged (`CommSvc:3020-3024`).
2. `visibleService`: the host app's service, called with authorization off in its own transaction (`:3026-3027`).
3. `parentEntityName` with `parentField`: seen as the parent record is, up to five levels; with no parent, by
   `organizationField` if named, else a system administrator's (`:3028-3041`).
4. `organizationField`: the record's organization is one of the user's (`:3042-3046`).
5. None of these: a system administrator's alone, unless `codeRule` holds or `publicRead` is `Y` (`:3047-3051`). An
   EECA logs such a row when it is loaded (`mr-mantle/entity/RecordLinkType.eecas.xml:22-25`).

A failed check is "not visible" and logged (`CommSvc:3077-3092`). Mantle seeds 75 rows (`CommEnt:440-518`), mr-boss 22
more (`mr-boss/data/BossSetupRecordTypesData.xml`). `ConfidentialRecordType [recordEntityName]` marks the types whose
notices go only to the users named (`CommEnt:401-411`). The framework uses the same pair on `ChatRoom`,
`NotificationMessage`, `AgentConversation` and `ResourceDriveRecordFolder` and reaches the registry through a
registered service name, not the entity (`runtime/components/base/framework/entity/ScreenEntities.xml:222`).

The pairs in this domain:

| Entity | Fields now | Points at | Proposed |
|---|---|---|---|
| `CommunicationEventRecord` | `recordEntityName` (`text-medium`), `recordId` (`id`), both in the key | any registered type without its own join | As is. The convention's reference form. |
| `EmailMessageRecord` | the same, in the key | the same, held until the mail is sent | As is. |
| `RecordFollower` | the same, in the key, with `userId` | any registered type | As is. |
| `FormInvitation` | `recordEntityName`, `recordId` (the holder: the `Request`); `contextEntityName`, `contextId` (the `CaseSlaEpisode` or the `Request`; `mr-mantle/service/mantle/request/CaseFeedback.js:404-406`) | full names; the context may be an entity that is not registered | `contextRecordEntityName`, `contextRecordId` (the prefix form). The rule "always a registered type" cannot hold for a context such as `CaseSlaEpisode` or `EventRegistrationPolicy` unless they are registered: state the rule as "registered when the record services are used on it". |
| `FormPublication` | `contextEntityName`, `contextId` | a campaign, an event's policy (`mr-mantle/service/mantle/marketing/MarketingEngagement.js:146`, `MarketingPortal.js:621`) | `contextRecordEntityName`, `contextRecordId`. |
| `ExternalAccessCapability` | `recordType` (`id`), `recordId` | Not an entity name: a key of the `records` map in `mr-mantle/service/mantle/party/ExternalAccess.js:25-227` (`Invoice`, `Order`, `Quote`, `SalesOrder`, `Request`, `RequestCategory`, `ReturnHeader`, `FormInvitation`, `EventRegistration`). `Order`, `Quote` and `SalesOrder` are all `OrderHeader` with different rules. | Keep the kind, named as the code it is (`recordKindCode`), and add `recordEntityName` filled from the kind, so a party merge and the migration find the row by the common pair. |
| `UserLifecycleOperationStep` | `resourceKind` (`text-short`), `resourceId` (`text-medium`), `resourceName` | an owner app's resource by the owner's own name (`PartyEnt:414-420`), never read as an entity | As is: a provider's reference, not a record reference. |
| `MessageDelivery` | `eventKey` (`text-medium`), such as `shopDownloads:ORDER` (`PartyEnt:444-445`) | a record id inside a text key | See "Queues and deliveries": add the pair beside the key. |
| `MessageSuppression` | `sourceRef` (`text-medium`): a delivery id or a report's message id | text | `sourceMessageDeliveryId` as a field when the source is a delivery; the text stays for the rest. |
| `SupplierScorecardEvidence` | typed fields: `orderId`, `assetReceiptId`, `qualityInspectionId`, `invoiceId`, `requestId` | five known types | As is: typed fields are right when the set is closed. |
| `RecordLinkType` | `parentEntityName` | another registered type | As is. |

`CommunicationEventRecord` and `RecordFollower` hold an entity name in their key. That is K6's "registry by its
code-owned name", but it is the place an entity rename lands: the ETL list of M3 is these three entities plus the
framework's four, `RecordContent`, and `EntityAuditLog`.

### Policies and settings (M4)

As built (December 14): the organization is a field, the author is `createdByUserId`, filled by the engine, and
`changeReason` says why a row started. Ending a row leaves its reason alone: why it ended is the change reason of
`thruDate` in the audit log, which also has who changed a row that is edited in place.

| Entity | Key now | Differs from the one form |
|---|---|---|
| `SupplierScorecardPolicy` | `supplierScorecardPolicyId` | In the form. |
| `SupplierScorecardCriterion` | `supplierScorecardCriterionId` | In the form; the metric is a scope and a field. |
| `SupplierScorecardAction` | `[scorecardActionId]` | In the form; key name only. |
| `SupplierProfile` | `[supplierProfileId]`, dated rows per organization and supplier | In the form. It also holds `approvalStatusId` and the purchase block, which change on their own; each change is a new dated row, so the status's history is the rows. `selfBillingIndicator` has the suffix Q9 renames (`isSelfBilling`). |
| `PartySetting` with `PartySettingType`, `PartySettingTypeRole` (legacy) | `[partyId, partySettingTypeId]` | The name-and-value store: about 30 types seeded in entity files and about 37 in data files. `settingValue` is `text-medium`, validated by `validRegexp` or `enumTypeId`. Not only add-on settings: 36 service files of the product name it. Projects kept JSON objects in the 255 characters of eight `Proj*` types; they are columns of `ProjectPolicy` now. |
| `PartyRelationshipSetting` (legacy) | `[partyRelationshipId, partySettingTypeId]` | The same store for one relationship; read first by `get#PartySettingValue` (`PartyServices.xml:1672-1682`). Keep. |
| `MessageSendingProfile` | `[sendingProfileId]` | A named, dated configuration row, several per organization: not a policy. Its `lastCheckDate` and `lastCheckReady` are section 6's. |
| `FormPurpose` | `[purposeEnumId]` | A registry by a code-owned name; keep. |

The Projects settings are typed: an organization's in `ProjectPolicy`, dated, and a project's lists and named records
in `ProjectProfile` ([Work](Work.md#policies-and-settings-m4)). `PartySetting.settingValue` keeps its type: its
relationship to `Enumeration` joins on it (`PartyEnt:1611-1613`), so it cannot be widened without losing that.

### Approvals and decisions (M5, Q4)

| What | Fields | In the one model | Self-approval today |
|---|---|---|---|
| `Agreement.approvedRevision`, `approvedDate` | Set when the last step of a purchase approval completes (`PurchaseAgreements.js:1042`). The decision itself is a `PurchaseApprovalDecision` of the order domain with the agreement as source (`:36`, `:974-1050`). | Subject: the agreement; revision: `agreementRevision`; policy and step: the decision's `approvalPolicyId` (`:1024`); outcome, who, when, why: the decision. The two columns stay on `Agreement` as the result a release checks (`:692`); they are not a second record of the decision. | The authors of a revision are read from the audit log of `agreementRevision` (`:218-226`) and refused by `PurchaseApprovals.js` `refusalFor` (`:1003-1005`); that module is the Order read's. |
| `SupplierProfile.approvalStatusId` | A status on the dated profile row; `changedByUserId`, `changeReason`. | Subject: the supplier for an organization; outcome: the status; who, when, why: the row. No policy, no steps, no revision. A candidate for an `Approval` with one step, or left as a status: the Order read decides with the purchase approvals. | None beyond the permission: a change of the status needs `PURCHASE_APPROVE` (`SupplierProfile.js:113-120`); the user who asked may be the one who approves. |
| `MessageDelivery.resolvedByUserId`, `resolvedDate`, `resolutionNote` | The reviewer's outcome of an uncertain delivery (`mr-mantle/entity/party/PartyAndAgreementExtensions.xml:39-44`). | Not an approval: a review of a send that may have gone out. Stays. | Not applicable. |
| `PartyNotDuplicate` | `decidedByUserId`, `decidedDate`, `comments`, keyed by the pair. | Not an approval: a standing fact about two parties. Stays. | Not applicable. |

Sales agreements write `agreementRevision` and nothing about approval: `SalesAgreements.js` has no approval step
(no match for "approv" in the file).

### Operation keys (M6)

| Entity | Field | Type | Unique index | How a retry is safe | Race |
|---|---|---|---|---|---|
| `UserInvitation` | `operationKey` | `text-medium` | Yes (`PartyEnt:352`) | Read first, the earlier row answered (`mr-mantle/service/mantle/party/Invitations.js:345-347`, `:520`) | The index refuses the second insert; the caller gets an error, not the first answer. |
| `UserLifecycleOperation` | `operationKey` | `text-medium` | Yes (`PartyEnt:395`) | Read first (`mr-mantle/service/mantle/party/Lifecycle.js:525-527`, `:1074-1075`); People's calls derive the key from the employment change (`:1161`, `:1285`) | As above. |
| `AgreementRelease` | `operationKey` | `text-short` | No | The receipt entity: `lib.operation` (`PurchaseAgreements.js:812`) is `mr-mantle/service/mantle/ledger/EntityLib.js:227`, after a lock on the organization (`mr-mantle/service/mantle/account/InvoiceWorkflowLib.js:234-237`); the field on the row is a back reference | No: serialized by the lock. |
| `SupplierScorecard` | `operationKey` | `id` | No | The same receipt (`SupplierScorecards.js:902-903`); one operation writes a row per supplier, so the field cannot be unique | No. |
| `FormSubmission` | `requestKey` with `payloadDigest` | `text-medium` | Yes (`PartyEnt:215`) | A repeat answers the first; the same key with another payload is refused (`PartyEnt:190-192`) | Code path not read. |
| `FormInvitation` | `invitationKey` | `text-medium` | Yes (`PartyEnt:273`) | One per case or resolution | Code path not read. |
| `MessageDelivery` | `eventKey` with recipient, channel, template | `text-medium` | Yes, on the four (`PartyEnt:500-505`) | Read first, the earlier row answered (`mr-mantle/service/mantle/party/MessageDeliveries.js:74-75`); the create is in its own transaction (`:91`) | The index refuses the second; the caller gets an error. |
| `MessageDeliveryReport` | `emailMessageId` | `id` | Yes (`PartyEnt:758`) | One row a message | Not read. |

One name and type: `operationKey`, `text-medium`, for the first four; the other four are natural keys of their
event and keep their names. The receipt used by `AgreementRelease` and `SupplierScorecard` is the ledger's
`PostingOperation`, used here for operations that post nothing; when the receipts merge into the framework's
`OperationResult` (M6), these two are among its callers.

Built (December 16, 4E): `AgreementRelease` and `SupplierScorecard` keys are `text-medium`; both already claim the receipt
through `lib.operation` (`PurchaseAgreements.js:801`, `SupplierScorecards.js:869`), now the framework's scoped
`OperationReceipt` beside `PostingOperation`. Evidence of a replay and a changed-input refusal: `SupplierScorecards.spec.js`.

### Queues and deliveries (M7)

`MessageDelivery` is the ledger: one row per event, recipient, channel and template, its attempts
(`MessageDeliveryAttempt`), the later facts once each (`MessageDeliveryReceipt`) and each bounce or complaint message
read (`MessageDeliveryReport`).

**Delivery identity (M7).** Preserve the event, party, channel and template match for party notices.
`party/MessageDeliveries.js:63–75` requires a party. Invoices can name two addresses for one party or one
with no party. Use a stable destination within the issue for these, with explicit uniqueness and no fabricated
party. Preserve consent and suppression checks. The current independent queue insert and nested send
(lines 89–147 and 353–391) cannot make an invoice rollback safe. Commit its destinations in the issuing
transaction. Record a durable attempt before transport. Treat an interrupted external handoff as uncertain.
Use provider evidence to reconcile acceptance or refusal. Retry automatically only after verified
nonacceptance when retryable, or under guaranteed idempotency for that request. Otherwise hold the
attempt for authorized review. Record actor, reason, time and outcome. Keep independent destinations moving.
See [Accounting](Accounting.md#invoice-delivery) and [forum recovery](Marketing-Public.md).
- **Who uses it** (`queue#Delivery`): sales quotes (`mr-mantle/service/mantle/order/SalesQuoteIssues.js`,
  `SalesQuoteRequests.js`), sales orders (`SalesOrders.js`), cart recovery (`CartRecovery.js`), event registration
  notices (`mr-mantle/service/mantle/work/EventRegistrationNotices.js`), the support portal
  (`mr-mantle/service/mantle/request/SupportPortal.js`), store reviews, subscriptions and downloads
  (`mr-mantle/service/mantle/product/StoreReviews.js`, `ShopSubscriptions.js`, `ShopFulfillment.js`), and Marketing's
  sends, automations and portal (`mr-mantle/service/mantle/marketing/MarketingDispatch.js`, `MarketingSends.js`,
  `MarketingPortal.js`, `MarketingAutomations.js`). SMS goes through it too (`MessageSms.js`).
- **Who does not, in this domain**: `FormInvitation` keeps its own send state (`attemptCount`, `lastError`,
  `emailMessageId`, `nextReminderDate`) and its sender calls `send#EmailTemplate` with its own retry
  (`mr-mantle/service/mantle/request/CaseFeedback.js:469`, `:520-523`); `UserInvitation` mails directly with no retry
  (`Invitations.js:284`, `mailSent`). Both can queue a delivery (the event key the invitation and its send number) and
  keep only what is theirs: the schedule, the reminder count, the response. 28 files of mr-mantle call
  `send#EmailTemplate`; the others are for their own domains' reads.
- **Relation to the framework's `EmailMessage`**: each attempt hands off to `send#EmailTemplate`
  (`MessageDeliveries.js:358`) and records the `emailMessageId` on the attempt (`:296`); a bounce marked on a sent
  message comes back by an EECA (`mr-mantle/entity/EmailMessage.eecas.xml`, `handle#BouncedMessage`) and reports read
  by the intake are keyed by their own `EmailMessage` (`MessageDeliveryReport`). `templateKey` is the `EmailTemplate`
  id; `MessageTemplate` is Comms' library entry over one `EmailTemplate` (`emailTemplateId`).
- **Relation to consent and lists**: the consent snapshot is taken at each attempt (`MessageDeliveries.js:172-199`,
  `:211-245`) from `PartyConsent`, the list's row and `PartyContactMech.allowSolicitation`; `MessageSuppression` is
  checked after it (`:262-276`, `:350`). The recipient list of a campaign links to the delivery from the Marketing side.

Field changes, all on new entities: `attempts` to `attemptCount` (`MessageDelivery`, `MessageDeliveryReport`);
`stateEnumId` to `statusId` with status items (it is a lifecycle with retries, section 6); the key renames of K3; and
the event's record beside `eventKey`: `recordEntityName` and `recordId`, optional, so that "the deliveries about this
order" is a find and a party merge or the migration can see the id that is inside the key today.
`consentJson` is `text-medium` and holds record ids (section 6).

Built (December 15): `attempts` is `attemptCount` (`MessageDelivery`, `MessageDeliveryReport`), and `MessageDelivery` has the
rest of M7's set (`lastAttemptDate`, `leaseOwner`, `leaseExpireDate`) and `recordEntityName` with `recordId`. An attempt is
three steps (`MessageDeliveries.js`): the checks and the build under the delivery's lock, ending in the claim (state
`MdsSending`, the lease, the attempt's row `pending` with its random `attemptKey`, committed); the hand-off in no transaction
of the ledger's, the key in the message's `X-Mantle-Delivery` header; the answer in another transaction. `run#Deliveries`
first settles a delivery left sending past its lease by the stored `EmailMessage` of the key: sent with its Message-ID, sent;
refused, tried again; no message at all, the stalled attempt is abandoned (fenced: the hand-off checks the claim, renewing
its lease, immediately before it, and refuses an abandoned one) and a new claim tries it; a draft or a ready message with no
outcome, `MdsUncertain` with that message, for `resolve#Delivery` (`MESSAGE_DELIVERY_REVIEW`). The mail queue knows a
message as the ledger's by its attempt or by the key in its header (`find#MailOutcomeOwners`), so it never sends it again; a
source whose message keeps a secret it must not store (an invitation's link, `storeMessage` false) leaves no evidence and
goes to review. The due deliveries go an organization or site at a time in turn. `queue#Delivery` takes `inTransaction`
(the caller's commit) and `consentOptOut` (a notice sent unless its purpose is withdrawn for its site, the forum's).
`stateEnumId` stays (its rename to `statusId` is not built). `UserInvitation` and the case `FormInvitation` send through
it (#41): one delivery a send (`MdsrcUserInvitation`, `MdsrcFormInvitation`, the case feedback's first send and each
reminder), queued with the invitation and attempted after the commit. The build makes the link at each attempt (a staff
invitation's token, a feedback invitation's capability, which ends the invitation's earlier ones, so one link is in force),
keeps it out of the stored messages (`storeMessage` false: an attempt left by a stopped worker goes to review), and
suppresses a send a later one replaced (the send number). The invitation keeps its schedule, reminders and response
(`FormInvitation.emailMessageId` is no longer written).

### Consent and suppression (M9)

The first pass's proposal is largely how it already works here:

| Record | What it is | Who writes it |
|---|---|---|
| `PartyConsent` | History only, a row per change: a party, an address or none, a purpose, an organization or global, a list for a subscription change (`PartyEnt:1105-1131`) | `store#` and `record#PartyConsent` (`ConsentServices.xml:60-210`); list subscribe and unsubscribe through `set#ContactListPartySubscription` (`:112-118`, `:718`); an SMS STOP, from an EECA on the framework's `SmsOptOut` (`MessageSms.js:263-276`); a store's checkout opt-in |
| `MessageSuppression` | A destination no delivery may reach, for one organization or all (`PartyEnt:546-565`) | bounce and complaint intake (`MessageDeliveryReports.js`), staff (`MessageSuppressions.js`) |
| `PartyContactMech.allowSolicitation` | A derived copy: `Y` while any marketing purpose is granted on the address | kept in step by `store#PartyConsent` (`ConsentServices.xml:195-206`); also settable directly through the contact services |
| `ContactListParty.statusId` | The state of one list's subscription | the Marketing read's |

Built (December 15, #26): `allowSolicitation` is derived from `PartyConsent`. A contact service that sets it
(`follow#SolicitationChoice`, from the `SolicitationChoiceConsent` entity rule): `N` records the address's withdrawal of its
granted marketing purposes (all of them with no row); `Y` grants nothing, as Java's did not and the import refuses, and the
flag is set back to what the rows give; a grant is `store#PartyConsent`'s, with its permission and evidence. The flag is
always the rows'. The ledger's topic consent, Marketing's eligibility (`SOLICITATION_REFUSED` is the
address's own withdrawal) and `get#PartyConsentState` (the Consent screens) read the rows. `PartyConsent.siteId` (R11)
scopes a row to a public site: it answers only for that site (`get#PartyConsentState` with `siteId`), never for another
site, an organization or the party as a whole, and a global withdrawal wins over it; purpose `PcpForumNotice`. The import
writes a withdrawal for each refused Java address (`java-contact-consent`). `SubscriptionRequest` is for the Marketing
read.

Other M8 and M9 items: `ContactBookShare` already has the share field set (`userId`, `userGroupId`,
`permissionEnumId`, `fromDate`, `thruDate`, a sequenced id). `ExternalAccessCapability.failedTries` is an attempt
counter on a token row ("the fifth ends it", `PartyEnt:45-46`) and stays with the token, renamed `attemptCount`.
The stored token hashes are `tokenDigest` (`ExternalAccessCapability`) and `tokenHash` (`UserInvitation`): one name.

## 4. Parallel legacy and new models (M10)

None of the eight areas of the first pass is in this domain. The read found these:

| Area | Legacy side | New side | Does the new side read the legacy one | Proposed state |
|---|---|---|---|---|
| Notes on a party | `PartyNote`: written by the party services and mr-boss's contact page, read by four screens, the search document and the timeline (section 3) | A Comment event on the party, written by `log#RecordNote`, read by the timeline | Yes: the timeline merges both (`CommSvc:3916-3928`) | Decided (Q3): converted by the ETL and commented out. |
| Whether an address may be solicited | `PartyContactMech.allowSolicitation`, set by the contact services' forms (`ContactSvc:1439-1446`) and by the consent service | `PartyConsent` | Yes: the delivery check reads the flag beside the consent rows (`MessageDeliveries.js:238-241`); the consent service writes it (`ConsentServices.xml:203`) | Still the record, as a derived value only `store#PartyConsent` writes. The ETL writes a `PartyConsent` row (source import) for each Java address whose flag is set, so the two agree. |
| A not-a-duplicate decision | The `BossNotDuplicates` party setting (a comma list of party ids), from an earlier version of mr-boss | `PartyNotDuplicate` | No; a converter moves the rows (`mr-boss/service/ironstone/commons/ContactServices.xml:1397-1429`) | New to new, and no production system holds the old form: the converter and the setting type can go. |
| An agreement's amendments | `AgreementAddendum` (no code), the `AatAddendum` association type | `agreementRevision` with the audit log, and the approved PDF as `AgreementContent` of type `AcntApprovedVersion` (`PartyAndAgreementExtensions.xml:78-87`) | No | `AgreementAddendum`: converted is not possible in general (free text of an addendum has no revision); history only, or commented out as unused (section 5). |
| Verifying an address | `PartyContactMech.verifyCode`, `verifyCodeDate`, `verifyCodeAttempts`: no service or screen of MR Moqui reads or writes them (searched) | The unsubscribe verification is on the list's row and token (`ConsentServices.xml:726-831`) | No | The three fields are dead in MR Moqui. They stay as legacy fields (R36); a Java database's values are copied. Built (December 15): `verifyCode` is no longer audit-logged, and the Java audit import withholds its values (`audit.rs`). Audit rows an MR database wrote before need no cleanup: MR databases made before 0.1.0 are disposable (R28). |

## 5. Unused entities

Searched for each name as a word in every `.xml`, `.js`, `.qvue`, `.rs`, `.json`, `.ftl`, `.groovy` and `.html` file
under `runtime/components` and `crates`, and in the services of Moqui Java's components.

| Entity | In the first pass's list | Found | Result |
|---|---|---|---|
| `AgreementItemEmployment` | Yes | Its definition only (`mr-mantle/entity/party/AgreementEntities.xml:188`) | Confirmed unused. |
| `AgreementItemGeo` | Yes | Its definition only (`:199`) | Confirmed unused. |
| `AgreementAddendum` | No | Its definition (`:74`) and one plan document | Unused; nothing in Moqui Java's services either. |
| `AgreementItemWorkEffort` | No | Its definition (`:223`) and plan documents | Unused. |
| `AgreementItemParty` | No | Its definition (`:210`) and the list of party references the contact delete checks (`ContactBookServices.xml:1193`) | Nothing writes it. |
| `PartySystemMessage` | No | Its definition (`PartyEnt:1730`) and the same list (`ContactBookServices.xml:1191`) | Nothing writes it. |
| `EmplPositionClassPtyClsTp` | No | Its definition (`PartyEnt:290`) and a plan note that it is "not built" (`mr-boss/plan/impl-people.md:1178`) | Unused. |
| `PartyDimension` | No | Read by the segment evaluation (`MarketingSegments.js:758`), deleted with a contact (`ContactBookServices.xml:1254`), made by one test | Nothing in the product writes it; it is the input of a segment rule, so data loads it. Keep. |

The five added candidates join the two original retirements under R2. Report exclusions in the snapshot manifest.

## 6. Fields

### The organization (D1, Q7)

| Entity | Has it | How the organization is found for an existing row |
|---|---|---|
| `Agreement` | `organizationPartyId` (legacy) | |
| `AgreementRelease` (new) | No | `Agreement.organizationPartyId`. Add; no ETL (new). |
| `CommunicationEvent` (legacy) | No | No single rule: a list post by its list's owner, a note by its record, a message between two users by neither. Visibility already follows the parties and the records (`CommSvc:2155-2162`). No column: it is outside the rule (#28). |
| `ContactBook` (new) | `ownerPartyId`, described as "the organization a shared book belongs to" | Rename to `organizationPartyId`; a personal book has none. |
| `MessageDelivery` (new) | Yes, but empty when it names a store ("empty: its store's organization", `PartyEnt:459-461`) | Fill at `queue#Delivery` from the store, so the rule "set when made" holds. |
| `MessageDeliveryReport` (new) | No | Its delivery's, when the key is found; a report of an unknown key has none. Leave. |
| `PartyConsent`, `MessageSuppression` (new) | `organizationPartyId`, where empty means every organization | A scope, not the owner: a filter on it must let the empty rows through. Named as the rule's exception. |
| `PartyBadge`, `SupplierProfile`, `SupplierScorecard*`, `SupplierRisk`, `FormPublication`, `FormInvitation`, `FormSubmission`, `UserInvitation`, `UserLifecycleOperation`, `ExternalAccess*`, `MessageTemplate`, `MessageSendingProfile` | Yes | |
| `TimePeriod` (legacy) | `partyId`, "generally an internal organization" | The legacy name stays; it is the column. |
| `Party`, `PartyRelationship`, `ContactMech` and its kinds | No | Shared master data: `ownerPartyId` on `Party` is the data owner, not an internal organization. Not transactional. |

### Lists of ids in text (D2)

| Field | Holds | Read how | Proposed |
|---|---|---|---|
| `UserInvitation.bundleGroupIds` (`text-medium`) | `UserGroup` ids, a grant proposal | Split and checked when sent and when accepted (`PartyEnt:322-323`) | A join `UserInvitationGroup [userInvitationId, userGroupId]`: record ids, cut at 255 today. Built (December 16): the rows with a `sequenceNum` (the app's order, its root group first), written by `invite#User` and read at send and acceptance (`party/Invitations.js` `bundleIds`); the import's `bundleGroupIds` column and `bundleGroupIdList` parameter are unchanged; at most 50 bundles (`BUNDLES_TOO_MANY`). |
| `FormPurpose.accessEnumIds` (`text-medium`) | enumeration ids | As a whole, by the form services | Stays; `text-long`. Built (December 16). |
| `FormPurpose.editPermission`, `viewPermission` | permission names, any one admits | As a whole | Stay. |
| `ExternalAccessCapability.scopes` (`text-medium`) | scope codes the code owns | Split on each use | Stays; codes, not record ids. |
| `EmailMessageRecord.accessScreenLocation` (`text-long`) | screen locations | As a whole | Stays. |

### JSON holding record ids (D3)

| Field | Type | Holds | Proposed |
|---|---|---|---|
| `MessageDelivery.consentJson` | `text-medium` | As queued: the purpose, and for a topic `contactListId`, `organizationPartyId`, `contactMechId` (`MessageDeliveries.js:102-116`); rewritten at each attempt with the snapshot (`:288`) | Two things in one field. The queued inputs become fields (`consentPurposeEnumId`, `consentContactListId`, `consentOrganizationPartyId`, `consentContactMechId`); the snapshot stays JSON, `text-very-long`. |
| `MessageDelivery.parametersJson` | `text-long` | the template's parameters as handed off | `text-very-long`. Ids in it are a payload copy; they stay. |
| `MessageTemplateContent.variablesJson` | `text-long` | variable names, labels, fallbacks | `text-very-long`. No ids. |
| `PartySetting.settingValue` for the Projects types | `text-medium` | JSON objects | Section 3, M4. |

### Derived values on an edited row (D4)

| Field | Written by | Proposed |
|---|---|---|
| `MessageSendingProfile.lastCheckDate`, `lastCheckReady` | The readiness check (`mr-mantle/service/mantle/party/MessageSendingProfiles.js:405-406`), on a row whose other fields are audited configuration | A companion `MessageSendingProfileCheck [messageSendingProfileId]`, or left: one write per check a user asks for. Low priority. |
| `Party.hasDuplicates`, `lastDupCheckDate` (legacy) | The duplicate scan; cleared by the contact page (`mr-boss/service/ironstone/commons/ContactServices.xml:1265`) | A job's result on the busiest master row; each write re-feeds the party's search document, which also queries the flag (`PartyServices.xml:140-141`). A companion entity keyed by `partyId` would cost an ETL copy and a change to the document. Proposed: leave, as legacy. |
| `PartyContactMech.allowSolicitation` (legacy) | Section 4 | Kept, written by one service. |
| `Agreement.approvedRevision`, `approvedDate` | The approval's last step | Kept (section 3, M5). |
| `FormInvitation` counters, `UserInvitation.sendCount`, `ExternalAccessCapability.failedTries`, `CommunicationEventParty.readDate` | The row's own state | Kept: the row is that state. |

### Lifecycle or classification

| Field | Values | Lifecycle? | Proposed |
|---|---|---|---|
| `MessageDelivery.stateEnumId` | queued, sent, retry, failed, suppressed, uncertain | Yes: it moves, and a reviewer resolves | `statusId` to status items with a flow. |
| `FormInvitation.statusEnumId` (audited) | scheduled, sent, answered, expired, failed, not sent, withdrawn | Yes | `statusId`. |
| `FormSubmission.statusEnumId` | accepted, applied, effect failed | Yes, short | `statusId`. |
| `MessageDeliveryReport.statusEnumId` | applied, no change, unknown key, unreadable, ignored, failed | An outcome of reading one message, with a retry of the last | Classification: stays an enumeration, named `outcomeEnumId`. |
| `MessageDelivery.receiptEnumId`, `MessageDeliveryReceipt.receiptEnumId` | delivered, soft bounce, hard bounce, complaint | No: the strongest fact | Stays. |
| `PartyConsent.statusId` | granted, withdrawn, on rows never updated | No, but it is a status item already and read as one | Stays. |
| `SupplierProfile.approvalStatusId`, `UserInvitation.statusId`, `UserLifecycleOperation.statusId`, `UserLifecycleOperationStep.statusId` | | Yes | Already status items. |
| `MessageDeliveryAttempt.outcome` (`id`) | sent, retryable, permanent, uncertain, suppressed | A closed set the code owns | `outcomeCode`. |
| `ExternalAccessCapability.issuerKind` (`id`), `ExternalAccessContact.app` (`id`) | organization or contact; billing, supplier, support | Closed sets the code owns | `issuerKindCode`, `appCode`. |
| `UserLifecycleOperationStep.stepKind`, `resourceKind`, `ownerApp`, `reasonCode` | codes of the identity module and its providers | Code-owned | `stepKindCode`, `resourceKindCode`, `ownerAppCode`; `reasonCode` is right. |
| `UserLifecycleOperation.kindEnumId` | disable, removal, restore, provision | Classification | Stays. |

Built (December 16, 4E): `UserInvitation`'s relationship to its organization is titled `Organization` (short alias
`organization` kept), so its foreign key no longer shares a name with the one of `partyId` on MySQL; `MessageDelivery`'s
`consentJson` and `parametersJson` and `MessageTemplateContent.variablesJson` are `text-very-long` (type only).

## 7. The migration map

| Java entity and key | MR entity and key | How a row maps |
|---|---|---|
| `PartyContactMech` (party, mechanism, purpose, start) | `partyContactMechId` | Map all periods and dependent references. Preserve consent scope. |
| `PartyClassificationAppl` (party, class, start) | `partyClassificationApplId` | Preserve all intervals for as-of pricing. |
| `PartyGeoPoint` (party, point, start) | Pair subject to §2 | Check repeated keys. Use period ids if history is required. |
| `PartyContent` | Typed slots stay. Uploads move to `RecordContent`. | Map source ids by type and preserve references to the original version. |
| Content used by an action | Version and use references | Preserve issued originals and their evidence status independently of the working row. |
| `PartyNote [partyId, noteDate]` | `CommunicationEvent [communicationEventId]` with `CommunicationEventParty [communicationEventId, partyId, _NA_]` | A row becomes a Comment event (the field table of section 3); the id generated. Map `internalNote` to `audienceEnumId` (R12). Default uncertain visibility to internal. |
| `PartyBadgeScan [partyBadgeId, scanDate]` | `[partyBadgeScanId]` | Id generated; all fields copied, the two old key fields as fields. |
| `PartyDimension [partyId, uomDimensionTypeId, dimensionDate]` | `[partyDimensionId]` | Id generated; fields copied. |
| `PartyIdentification [partyId, partyIdTypeEnumId]` | `[partyIdentificationId]` | Id generated; fields copied. `idValue` is encrypted: it is decrypted with Java's key and sealed again after the new id is known, since the id is part of the sealed form. The ETL cannot do this yet ([Framework-Content 7.2](Framework-Content.md#72-what-the-etl-entities-can-express)). |
| `AgreementContent [agreementContentId]` | `RecordContent [recordContentId]` | `recordEntityName` `mantle.party.agreement.Agreement`, `recordId` the `agreementId`; `organizationPartyId` from the agreement; the shared fields copied; a new id, the old one kept in the ETL's map. |
| `CommunicationEventContent [communicationEventContentId]` | `RecordContent [recordContentId]` | `recordEntityName` `mantle.party.communication.CommunicationEvent`, `recordId` the event; `sequenceNum` copied; a new id. |
| `AgreementItemEmployment`, `AgreementItemGeo`, `AgreementAddendum`, `AgreementItemParty`, `AgreementItemWorkEffort`, `PartySystemMessage`, `EmplPositionClassPtyClsTp` | commented out | Report excluded rows (R2). |
| `PartyContactMech.allowSolicitation` | `PartyConsent` (#26) | Preserve purpose, address, scope and dates where established. Flag ambiguous grants. Never broaden permission on import. |

Unchanged legacy entities of the domain map one to one: `Party` (one new field, empty), `Person`, `Organization`,
`PartyRelationship`, `PartyRole`, `RoleType`, `PartySetting` and its types, `PartyBadge`, `PartyClassification`,
`ContactMech`, `PostalAddress`, `TelecomNumber`, `ContactMechPurpose`, `Agreement` and its item, term,
party and association entities, `CommunicationEvent` and its party, purpose, product and type entities,
`WikiPageCommunicationEvent`, `TimePeriod`, `TimePeriodType`.

`CommunicationEvent` maps one to one but for `audienceEnumId`, which the import must fill. An empty value reads as
internal (R12), so events copied unchanged would disappear from every client and customer view when the readers move to
the field. The rule is in [Request, the audience](Request.md#the-audience-on-existing-events).

**Public paths.** `service/mantle.rest.xml:84-92` names a party's identification by `partyIdTypeEnumId`, which no longer
finds one row. The path takes `partyIdentificationId`, and the list takes the type as a parameter. An old path with a
type is not kept (R34).

## 8. Size of the work

Re-estimate sync keys, role-aware file access, note indexing and evidence references.
The original file counts below measure references and include paths already fixed where noted.

Files that name each entity (services and scripts, screens and templates, data, tests), counted by word match in the
components; entity definitions left out. Most files that name `PartyContactMech` only read it and do not change.

| Change | Entities | Service | Screen | Data | Test |
|---|---|---|---|---|---|
| Period id | `PartyContactMech` | 53 (8 write) | 6 | 11 | 80 |
| | `PartyClassificationAppl` | 9 | 0 | 1 | 6 |
| Current-state candidate | `PartyGeoPoint` | 3 | 0 | 0 | 1 |
| Period id | `ContactBookParty` plus CardDAV delete projection | 5 | 1 | 2 | 6 |
| Sequenced id | `SupplierScorecardPolicy`, `SupplierScorecardCriterion` | 1 | 0 | 0 | 1 |
| | `PartyBadgeScan`, `PartyDimension` | 3 | 0 | 0 | 2 |
| | `PartyIdentification`, and its REST path | 12 and `mantle.rest.xml` | 1 | 0 | 13 |
| Party merge | Every converted entity with a party | `DuplicateServices.xml`, `MarketingPartyMerge.js` | 0 | 0 | 1 new |
| Notes | `PartyNote` | 7 | 7 | 1 | 4 |
| Content | `AgreementContent` | 9 | 3 | 1 | 6 |
| | `CommunicationEventContent` | 5 | 0 | 0 | 4 |
| | the registry (`RecordLinkType`) | 13 | 0 | 1 | 1 |
| Key and field renames (a file naming two entities of a row is counted twice) | `MessageDelivery` and its three | 21 | 0 | 1 | 25 |
| | `MessageSuppression`, `MessageSendingProfile` | 12 | 0 | 2 | 26 |
| | `FormInvitation`, `FormPublication` | 36 | 2 | 3 | 27 |
| | `UserInvitation`, `UserLifecycleOperation` | 7 | 2 | 4 | 23 |
| | `ExternalAccessCapability`, `ExternalAccessContact` | 20 | 0 | 0 | 30 |
| | `ContactProjection`, `SupplierScorecardAction` | 4 | 0 | 1 | 1 |
| Commented out | seven unused entities | 1 (two lines of one list) | 0 | 0 | 0 |

Rust names these entities in two test files only (`crates/moqui-host/tests/it/mantle_search.rs`,
`crates/moqui-core/src/script/runtime/framework_gaps_tests.rs`).

## 9. Corrections to the first pass

- **Where the entities are.** Every `mantle.party*` entity is defined in `mr-mantle/entity/party/*.xml`, the form,
  invitation and message entities included (`PartyEnt:88-777`). The only definitions elsewhere are two
  `extend-entity` that carry seed data (`mr-mantle/entity/010PartyTypesData.xml:18`, `:24`).
- **`SupplierScorecardCriterion` is not a dated association** (appendix, "Dated association, new"): it is a dated
  settings row with history, referred to by its date. It moves to the settings class with a sequenced id.
- **`PartyContent`** was listed with `WorkEffortContent` as "other entities refer to it". Nothing refers to it, and
  its three own fields are unused in MR Moqui. It stays as the party's typed slots (section 3).
- **M1.** The content entities are themselves registered record types, ruled in code beside their records, and
  their ids collide when merged. Both add work the first pass did not count.
- **M2.** A note is not always a `CommunicationEventRecord`: four record types have their own join and a party is
  linked by `CommunicationEventParty`. The event has no internal flag. The timeline already reads both models.
- **M3.** `ExternalAccessCapability.recordType` is a code-owned kind, three of whose values are one entity; it cannot
  be respelled as an entity name. The contexts of forms point at entities that are not registered.
- **M4.** `PartySetting` is the product's own store as much as an add-on's (36 service files), and holds JSON in 255
  characters for Projects.
- **M7.** Quote and registration notices already use `MessageDelivery`. In this domain the two senders outside it are
  `FormInvitation` and `UserInvitation`.
- **M9.** SMS opt-outs and list subscription changes already write `PartyConsent`. The remaining third answer in this
  domain is `PartyContactMech.allowSolicitation`.
- **Unused.** Five more legacy entities of the domain have no code (section 5).
- **K1 cost.** The 198 mentions of `PartyContactMech` are mostly reads through the current-row filter, which do not
  change; 8 service files write it (`ContactServices.xml`, `DuplicateServices.xml`, `ConsentServices.xml`,
  `ContactBookServices.xml`, `ShopCustomer.js`, `ShopCheckout.js`, `MarketingPortal.js`, `Employees.js`).

**Decisions from this read**

- Use `audienceEnumId` (R12) for notes. Keep `CommunicationEvent` outside D1 (#28).
- Apply R2 for retirements and #1 for identification ids. Keep the package split in R3.
- Move party uploads under #25, map consent under #26 and update search under #42.

**Not checked:** whether a past `asOf` reaches the segment evaluation; the code paths of `FormSubmission.requestKey` and
`FormInvitation.invitationKey`; `PurchaseApprovals.js` (the Order read's); the six `Proj*` setting types not read; the
screens of mr-boss and mr-pass beyond the files cited; the `.qvue` templates; `PartyRelationship`'s many writers
(its key is already sequenced); the `mantle.party.time` services (no proposal touches `TimePeriod`).
