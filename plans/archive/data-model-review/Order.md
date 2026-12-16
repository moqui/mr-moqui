# Data model review: order, sales, shipment and facility

The domain read of [Data-Model-Review](../Data-Model-Review.md) for `mantle.order`, `mantle.order.purchase`,
`mantle.order.return`, `mantle.sales.*`, `mantle.shipment`, `mantle.shipment.carrier` and `mantle.facility`: 102
entities, 72 legacy and 30 new. Read on 2026-12-12. Paths are relative to `runtime/components/addon/mr-mantle/` unless
they start with a component's name (`mr-boss/`, `mr-marble/`); `service/mantle/` is left off service paths where the
file name is unique (`order/SalesApprovals.js` is `service/mantle/order/SalesApprovals.js`).

## 1. Summary

- Use period ids for facility memberships, dated sales links and return assignments.
  Move order and facility notes to events, plain files to RecordContent and policy rows to sequenced ids.
- Forecasts and pipeline reports read the owner as of a past time. Preserve every `SalesOpportunityParty`
  period. Map any Java `OrderDecision` rows for historical reference. Split approval facts from events in
  `ReturnAuthorizationDecision`.
- Dropped: `ProductStoreApprove` as a parallel of `SalesApprovalPolicy` (it registers validation services, it is not
  an approval rule), and the claim that operation keys without a unique index can race here (each stands on the
  `PostingOperation` receipt).
- Split orders by seller, one of them the lead that carries the shared payment (§6). Preserve payment and shipment
  allocations.
  Include the six approval entities, recurrence and notes. One of the 34 service references to `OrderNote`
  uses text search to detect retries.

## 2. Keys

### Dated associations (Q1)

| Entity | Key now | Business match | Target key or treatment | Evidence |
|---|---|---|---|---|
| `FacilityContactMech` (legacy) | `[facilityId, contactMechId, contactMechPurposeId, fromDate]` | `[facilityId, contactMechId, contactMechPurposeId]` | `facilityContactMechId` | A change expires the row and makes one for a new `contactMechId`, a new key (`facility/ContactServices.xml:261-293`, `336-366`, `407-442`); every read is "in effect now" (`facility/ContactServices.xml:29-191`). |
| `FacilityParty` (legacy) | `[facilityId, partyId, roleTypeId, fromDate]` | `[facilityId, partyId, roleTypeId]` | `facilityPartyId` | Read only as of now: booking approvers (`work/ResourcePolicy.js:127-128`, `work/MaintenanceSettings.js:406-407`), the custodian of a vendor-custody facility (`shipment/Transfers.js:46`). Five views join it (four in `entity/facility/FacilityViews.xml`, and `ProductPriceAndFacilityParty` in `entity/product/`); three more join `FacilityContactMech`. |
| `FacilityFeature` (new) | `[facilityId, featureEnumId, fromDate]` | `[facilityId, featureEnumId]` | `facilityFeatureId` | One open row is enforced (`facility/FacilitySetup.js:377`); readers list or read now (`mr-boss/service/ironstone/maintenance/Resources.js:354`, `work/ResourcePolicy.js:907`). |
| `SalesOpportunityParty` (legacy) | `[salesOpportunityId, partyId, roleTypeId, fromDate]` | `[salesOpportunityId, partyId, roleTypeId]` | `salesOpportunityPartyId` | The owner and team of a deal are read as of a past time: `sales/SalesForecasts.js:214-223` (`ownedAt`), `232-237`; `sales/SalesPipelineReports.js:110-118` (`idsWith`), `211-222` (`peopleAt`). A deal handed A, B, A needs both of A's periods as rows, or those reports read the audit log. |
| `SalesLeadSourceBinding` (new) | `[dataSourceId, organizationPartyId, fromDate]` | `[dataSourceId, organizationPartyId]` | `salesLeadSourceBindingId` | Read as offered now (`sales/SalesSettings.js:516`, `581`). |
| `ReturnParty` (new) | `[returnId, partyId, roleTypeId, fromDate]` | `[returnId, partyId, roleTypeId]` | `returnPartyId` | One role in use (`Assignee`), read as current (`order/ReturnPolicies.js:144`). |
| `FacilityGroupMember` | facility, group, start | facility, group | `facilityGroupMemberId` | Retained with its group under R2. |
| `PartyCarrierAccount` | date in key | | Retire | See §5. |

End by period id and create another on return. Lock the return during reassignment. Resolve the current
assignee at the action time and verify that A → B → A leaves both periods for A and one active assignee.
Check the following writers before conversion.

| Service | Where | Case |
|---|---|---|
| `store#FacilityFeature` | `facility/FacilitySetup.js:377-384` | A feature ended, then given again. |
| `store#LeadSource` (the binding) | `sales/SalesSettings.js:558-567` | A source's offer to an organization ended, then offered again. |
| Return assignee | `order/ReturnPolicies.js:786-796` (`setAssignee`) | An assignee replaced, then assigned again. The return's revision reads `ReturnParty.lastUpdatedStamp` (`order/ReturnPolicies.js:125-129`); an update moves it as a create does. |
| Booking approver | `work/ResourcePolicy.js:781-786` (`FacilityParty` and `AssetPartyAssignment`) | An approver added; whether one who returns gets a second row was not checked (it turns on `approverRows(resource, true)`). |
| Opportunity parties | `sales/SalesOpportunities.js:263-279` (`startParty`, `endParty`, `setOnly`) | Keep each assignment under its own id. Verify historical forecasts across a gap. |

`party/ContactServices.xml:732`, `1058`, `1311` create a `FacilityContactMech` for a new contact mechanism: no second
row. Data: `mr-boss/data/demo/70Sales.xml` has 33 `SalesOpportunityParty` rows and no repeated natural key; the
demo's five `FacilityFeature` rows (`mr-boss/data/demo/22MaintenanceAssets.xml`) were not checked for one.

### Dated settings rows and events keyed by their time

| Entity | Key now | New key | What refers to the row by its date today |
|---|---|---|---|
| `PurchasePolicy` (new) | `[organizationPartyId, fromDate]` | `purchasePolicyId` | `PurchaseApprovalDecision.policyFromDate` (`order/PurchaseOrders.js:658`, `order/PurchaseApprovals.js:830`, `order/Awards.js:1520`) becomes `purchasePolicyId`; `get#` and `check#PurchasePolicy` return `policyFromDate` and take `expectedFromDate` as the concurrency token (`order/PurchaseServices.xml:25-56`, `127-153`; `order/PurchasePolicy.js:181`, `295`). |
| `WarehousePolicy` (new) | `[organizationPartyId, policyType, facilityId, productId, fromDate]` | `warehousePolicyId` | `expectedFromDate` (`facility/WarehousePolicy.js:359`); the row in effect is ended by its full key (`:370`). |
| `OrderDecision` (legacy) | `[orderId, decisionDate]` | Converted (M5) | `freeDate` probes for a free millisecond before each create (`order/SalesApprovals.js:933-937`, called at `:960`, `:1058`, `:1290`); a superseded row is updated by its date (`:1145`). |
| `OrderDecisionReason` (legacy) | `[orderId, decisionDate, decisionReasonEnumId]` | Goes ([5](#5-unused-entities)) | Nothing. |
| `OrderNote` (legacy) | `[orderId, noteDate]` | Converted (M2) | `update#` and `delete#OrderNote` take `noteDate` (`order/OrderServices.xml:1681-1706`; `mr-marble/screen/SimpleScreens/Order/OrderDetail.xml:160-161`); `order/StoreOperations.js:1289-1292` picks a note date no row of the order has. |
| `FacilityNote` (legacy) | `[facilityId, noteDate]` | Converted (M2) | `mr-marble/screen/SimpleScreens/Facility/EditFacility.xml:48` updates by key. |

The existing `expectedFromDate` check spans 16 service files and 11 BOSS screens across domains.
Carry the id and original `lastUpdatedStamp` through services and forms. Reject stale corrections even
when the id stays the same. Lock the schedule scope and recheck affected periods, including a future
successor inserted since the form loaded.

### A match dimension or a type in the key (K2)

| Entity | Key | One row per value a rule? | Proposal |
|---|---|---|---|
| `WarehousePolicy` | `policyType` (text, default `'tracking'`), `facilityId` and `productId` with `_NA_` for "any" (`entity/facility/FacilityEntities.xml:486-490`) | One row per scope and start is checked in the service (`facility/WarehousePolicy.js:362`), not needed in the key. The lookup layers organization, facility, product, facility and product (`:159-180`), and for the operation family a location type too (`:218-229`). | `warehousePolicyId`; `policyTypeCode` (the code owns `tracking`, `operation`, `reservation`: three families with disjoint columns on one row); `facilityId` and `productId` empty for "any"; a non-unique index on the scope and `fromDate`. A scope by product category is then a new field. |
| `SalesPolicyThreshold` | `[salesPolicyId, currencyUomId]` | Yes: one threshold per currency of a policy row; a successor copies them (`entity/sales/NeedAnd...Entities.xml:355-365`). | Keep. |
| `ReturnItemBilling` (legacy) | `[returnId, returnItemSeqId, invoiceId, invoiceItemSeqId]`, now with eight settlement fields | One row per return item and credit line; each settlement makes its own invoice (`order/ReturnSettlement.js:751-758`). Whether two settlements can reach one invoice item was not checked. | Keep; `OrderItemBilling` has a sequenced id for the same join, so this is the one to revisit if the check fails. |
| `FacilityPrinter` (legacy) | `[facilityId, printerPurposeEnumId]`, dates added as fields | Yes: one printer of a purpose at a facility (`facility/Printing.js:113-116`, `:164`). | Keep. |
| `FacilityLocationType`, `ShipmentContactMech`, `ShippingGatewayOption`, `CarrierShipmentMethod`, `ProductFacility` (legacy) | a type or second id in the key | Yes in each. | Keep. |

`ReturnPolicy`, `ReturnReasonPolicy`, `PutawayRule`, `CountSchedule`, `PurchaseApprovalPolicy` and
`SalesApprovalPolicy` are match tables with a sequenced id and the dimensions as fields: the right form already.

### Key names (K3)

| Entity | Key now | New name | Also renamed |
|---|---|---|---|
| `SalesQuoteIssue` | `issueId` | `salesQuoteIssueId` | `SalesQuoteResponse.issueId` |
| `SalesQuoteResponse` | `responseId` (shared with the next) | `salesQuoteResponseId` | |
| `SupplierPortalResponse` | `responseId` | `supplierPortalResponseId` | |
| `ShipmentPickException` | `exceptionId` | `shipmentPickExceptionId` | |
| `StoreCheckout` | `checkoutId` | `storeCheckoutId` | `PortalPaymentAttempt.checkoutId` (accounting) |
| `StoreCartAccess` | `cartAccessId` | `storeCartAccessId` | `StoreCheckout.cartAccessId`, `mergedToCartAccessId` |
| `ReturnPolicy.previousPolicyId` | | `previousReturnPolicyId`, as `previousPutawayRuleId` and `previousCountScheduleId` are | |

`Delivery.deliveryId` and `SalesOpportunityStage.opportunityStageId` are legacy and keep their names.

Built (December 16, K3 batch 4D): the keys of the table are named for their entities, with `SalesQuoteResponse.salesQuoteIssueId`,
`PortalPaymentAttempt.storeCheckoutId`, `StoreCheckout.storeCartAccessId`, `StoreCartAccess.mergedToStoreCartAccessId`,
`ShipmentPickException`'s key-map from `Request.pickExceptionId` and `ReturnPolicy.previousReturnPolicyId`. The service parameters,
the answers (`issueId`, `responseId`, `exceptionId`, the short pick notice's payload, `find#Policies`' `previousPolicyId`), the
stored operation results and the BOSS checkout and payment attempt data documents (`fieldNameAlias="checkoutId"`) keep the former
names. `OrderItem.priceListId` and `.priceRuleId` (port-added) are `productPriceListId` and `productPriceRuleId` (Product's K3);
`create#OrderItem` and `update#OrderItem` keep `priceListId` and `priceRuleId` as parameters. No REST path holds any of these keys
(R34 has nothing to change). All the entities are new or port-added: no Java import set changes. A database made before this
change is cleaned and loaded again (R28).

### Extensions (K5)

| Parent | Fields | Extension | Readers and writers | Recommendation |
|---|---|---|---|---|
| `OrderHeader` | Twelve `recur*` and `lastOrderedDate`. Legacy: `recurCronExpression`, `lastOrderedDate`, `recurAutoInvoice` (`entity/order/OrderEntities.xml:98-100`). New: `recurTimeZone`, `recurFromDate`, `recurThruDate`, `recurPausedDate`, `recurResumedDate`, `recurAgreementId`, `recurRevision`, `recurFailureDate`, `recurFailureMessage`, `recurOccurrenceDate` (`entity/order/OrderAndPurchaseAndReturnExtensions.xml:219-242`) | `OrderRecurrence [orderId]` for the twelve of a base; `recurOccurrenceDate` is a fact of the generated order and stays on `OrderHeader` beside `parentOrderId` | Written by `order/SalesRecurrence.js` (71 mentions), `order/OrderServices.xml` (22: the worker `create#RecurringOrders` `:2912-2942`, `create#RecurringOrder`, `clone#Order`), `product/ShopSubscriptions.js`, `party/ShopCustomer.js`. Read by `mr-boss/screen/Sales/Agreements/RecurringOrders.xml`, `mr-marble/screen/SimpleScreens/Order/OrderDetail.xml`, `mr-marble/template/order/RecurrenceActions.xml`, `OrderRecurrence.js`. 13 service, 7 screen and template, 10 test files. | Do it. The type value that implies it exists: `orderPurposeEnumId = OrpRecurringTemplate`. It also takes the worker's stamps (`lastOrderedDate`, `recurFailureDate`, `recurFailureMessage`) off the audited order row (D4). The worker's find (`order/OrderServices.xml:2920-2925`) becomes a find on the extension. Three legacy fields move: an ETL row. |
| `OrderHeader` | `templateDescription`, `templateValidityDays` (`...Extensions.xml:203-206`) | Keep on `OrderHeader` for `OrpSalesQuoteTemplate` | `order/SalesQuoteTemplates.js` (11), `mr-boss/screen/Sales/Quotes/QuoteTemplates.xml`, `QuoteTemplateDetail.xml` | Keep the existing design. Leave both fields empty on a quote made from the template. |
| `OrderPart` | `acknowledgedRevision`, `acknowledgementEnumId`, `acknowledgedDate`, `acknowledgementNote` (`...Extensions.xml:93-102`) | Keep on `OrderPart` | 5 Mantle service files, 3 BOSS, 4 Marble, 4 tests | Keep audit history. Only acknowledgment of the current order revision counts. |
| `OrderItem` | Price provenance: `calculatedUnitAmount`, `priceSource`, `priceOverrideReason`, `priceOverrideUserId`, `priceOverrideDate`, `priceListId`, `priceRuleId`, `productStandardCostId` | None | Every priced line has a `priceSource` (`...Extensions.xml:184-187`); approvals read the override user (`order/SalesApprovals.js:722`); 17 Mantle service files | Stay: general to every line. `priceSource` is a code the code owns: `priceSourceCode`. |
| `OrderItem` | `promisedDate`, `promisedQuantity`, `salesOrderId`, `salesOrderItemSeqId` (purchase lines) | None proposed | 9 Mantle and 5 BOSS service files, 4 PASS screens | Stay: read with the line in every purchase list. |
| `ShipmentPackageRouteSeg` | 61 fields, 51 legacy, including parallel outbound and return groups | `ShipmentPackageLabel` with a sequenced id per issuance | 47 service mentions in the original inventory | Keep routing, package movement and delivery proof on the segment. Retain `ShippingGatewayRequest` per gateway request. |

Built (December 15): `OrderRecurrence [orderId]` (`one-nofk` to the order and the agreement) with the twelve, their audit
flags kept; `OrderHeaderAndRecurrence` is a base as the worker and Sales read it. `update#OrderRecur` and Shop's base make
the row; `get#OrderDisplayInfo` answers it as `orderRecurrence`. The extension has no organization of its own (an order is
filtered by its seller or buyer): outside the order services it is read only through `OrderHeaderAndRecurrence`, whose
`OrderHeader` member the organization filters bound, so K5's protection is carried by the order's filter. `java-orders`
writes a row for each Java header with a cadence on the order that keeps the Java id; a base the import splits by seller
fails its other orders' recurrence for review (`recurrence_seller_split`).

**Label history.** `Shipping.js:710–730,771–790` clears a refunded outbound label before replacement.
Changing carriers can also detach a return label without a refund. Keep both facts. Link each issuance
to its segment, direction, carrier, tracking, cost, gateway ids, files and request history. Use M1 for
relied-on versions. A reprint or recovered request resolves the original issuance. A replacement creates
another id. Serialize replacement and verify a failed purchase leaves the earlier history intact.
Check refund, independent return, manual tracking and replacement (`WarehouseShipping.spec.js:604–654`,
`ShippoGateway.spec.js:982–1001`).

## 3. Merges

### Content (M1, Q2)

| Entity | Result | Facts of its own, and what refers to it |
|---|---|---|
| `OrderContent` (legacy) | Stays | `orderItemSeqId`, `partyId`, `roleTypeId`, `viewedDate`. Referred to by `OrderEmailMessage.orderContentId` (`...Extensions.xml:58-61`), `ServiceAcceptance.orderContentId` (`entity/order/PurchaseEntities.xml:33`), `SalesQuoteIssue.orderContentId` and `SalesQuoteResponse.evidenceOrderContentId` (`entity/sales/NeedAnd...Entities.xml:448`, `:493`), its own `RecordLinkType` row (`entity/party/CommunicationEntities.xml:487`) and the EECA that moves the order's revision (`entity/Order.eecas.xml:28`). Gains an optional `contentHash` (12, #53, proposed), since it holds purchase orders, confirmations and quotes as sent; see [Party, The content hash](Party.md#the-content-hash) for what that EECA does with an update of it. |
| `ShipmentContent` (legacy) | Stays | `productId`, `shipmentPackageSeqId`, `shipmentRouteSegmentSeqId`. |
| `ReturnContent` (new) | Merges | Plain shape. Written by `create#ReturnContent` (`order/ReturnServices.xml:1921-1975`), `order/ReturnPolicies.js:22` (the stored RMA, the label), `order/CustomerReturns.js:25` (customer evidence); read through the record files map (`party/CommunicationServices.xml:2333`, `mr-boss/service/ironstone/shared/RecordFilesServices.xml:66`). No view, no foreign key to it. |
| `SalesOpportunityContent` (new) | Merges | Plain shape. `sales/OpportunityServices.xml:619-659`, `party/CommunicationServices.xml:2352`, `sales/SalesIntake.js:649`. No view, no foreign key to it. |
| `FacilityContent` (legacy) | Merges in the ETL | Five fields: no `description`, no `userId`; the type is `facilityContentTypeEnumId`. Written only by `mr-boss/service/ironstone/shared/RecordFilesServices.xml:504`; `Facility` has a `contents` relationship (`entity/facility/FacilityEntities.xml:77`). |

One thing the merge must keep: each of these content entities is itself a registered record type with its own
visibility rule (`RecordLinkType` rows at `entity/party/CommunicationEntities.xml:482`, `:484`;
`party/RecordLinkTypes.js:48`, `:50`; the special cases at `party/CommunicationServices.xml:2794`, `:2823`). A
return's file "follows the return"; an opportunity's file is seen only by a Sales reader of that deal
(`party/CommunicationServices.xml:2167`, `:2226`). `RecordContent` has to decide by the owner's type.

### Notes (M2, Q3)

| Entity | Writers | Readers | What the conversion carries |
|---|---|---|---|
| `OrderNote` | `create#`, `update#`, `delete#OrderNote` (`order/OrderServices.xml:1666-1706`, `order/OrderNotes.js`); internal notes written by services as a log of what they did: `order/PurchaseRemainders.js:142`, `order/Sourcing.js:462`, `order/Awards.js:1443`, `:1745`, `order/PurchaseRevisions.js:660`, `order/PurchaseOrders.js:363`, `order/OrderBulkServices.xml:250`, `order/StoreOperations.js:1292`; the customer's note of an inbound order: `edi/X12Documents.js:301`, `product/StoreChannels.js:1197`; a copy to the drop-ship purchase order: `order/DropShip.js:302-303` | `get#OrderDisplayInfo` (`order/OrderInfoServices.xml:367`), the order master (`entity/order/OrderEntities.xml:291`), `clone#Order` (`order/OrderServices.xml:2832`), Marble `OrderDetail.xml` and `ShipmentDetail.xml:443`, `mr-boss/service/ironstone/purchasing/Awards.js:41`, the record chatter (`party/CommunicationServices.xml:2304`) | `noteText`, `noteDate`, `userId`, and `internalNote`: `order/DropShip.js:302` copies only the notes that are not internal to the supplier's order, so the flag decides what an outside party sees. Three behaviors ride on the entity and need a new home: the EECA that moves the order's revision on a note (`entity/Order.eecas.xml:40`, kind `note`); the award's retry check, which searches note text for `(award <operationKey>)` (`order/Awards.js:1238-1239`) and should read the operation receipt; and the free-date probe (`order/StoreOperations.js:1289-1291`), which goes. |
| `FacilityNote` | `create#FacilityNote` (`facility/FacilityServices.xml:239-246`), Marble `EditFacility.xml:46-48` | `EditFacility.xml:239`, the record chatter (`party/CommunicationServices.xml:2305`) | `noteText`, `noteDate`, `userId`. No internal flag. |

The chatter already shows both note entities beside communication events
(`party/CommunicationServices.xml:2300-2305`, `mr-boss/service/ironstone/shared/ChatterServices.xml:868`), so that
merge code goes with them.

### References to any record (M3)

| Entity | Fields now | Points at | Proposal |
|---|---|---|---|
| `PurchaseApprovalDecision` | `sourceEntityName` (`text-medium`), `sourceId`, `sourceRevision` | `OrderHeader` (`order/PurchaseOrders.js:649`), `Request` (`request/PurchaseRequests.js:364`, `:572`), and `Party` for a supplier, where the id is the supplier and the organization is a second column (`order/PurchaseApprovals.js:289-290`) | Goes into `Approval` (M5): `recordEntityName`, `recordId`. The supplier case is not one record: the subject is a `SupplierProfile` of an organization; the Party domain's read names its key. |
| `OrderHoldReason` | `sourceId` alone; the entity is implied by `holdTypeEnumId` | A `CreditHoldDecision` (`account/Credit.js:321`), a `Payment` (`order/ShopOperations.js:210`), and for a Change hold an order revision number, not an id (`order/PurchaseRevisions.js:110-123`) | `recordEntityName` and `recordId` for the first two; the revision in a field of its own (`startedRevision`, beside `appliedRevision`). |
| `SalesLeadIntake` | `sourceKindEnumId`, `sourceId` (`text-medium`) | A form response, a mail by its Message-ID, a communication event, a chat message, a voicemail (`entity/sales/NeedAnd...Entities.xml:237-238`): an outside key in several cases, unique with the kind | Not a record reference: name it `sourceKey`. |
| `TestCarrierLabel` | `requestReference` | A `ShippingGatewayRequest` id, as text, as a carrier would hold it | Leave. |

### Policies and settings (M4)

As built (December 14): the organization is a field, the author is `createdByUserId`, filled by the engine, and
`changeReason` says why a row started. Ending a row leaves its reason alone: why it ended is the change reason of
`thruDate` in the audit log, which also has who changed a row that is edited in place.

| Entity | Key now | Differs from the one form |
|---|---|---|
| `SalesPolicy` | `salesPolicyId` | In the form. |
| `PurchasePolicy` | `purchasePolicyId` | In the form. A correction changes a row in place (`PolicyPeriods.js`). |
| `WarehousePolicy` | `warehousePolicyId` | In the form, with the facility, the product and `policyType` as scopes; three families in one entity. |
| `ReturnPolicy` | `returnPolicyId` | In the form. A draft is a row with no `fromDate`, changed in place; `previousPolicyId` chain; two lists in text ([6](#6-fields)). |
| `ReturnReasonPolicy` | `returnReasonPolicyId` | In the form. It is an organization's view of an enumeration (M9): label, visibility, dates. M9 dropped the shared entity for such views, so it stays whole. |
| `PutawayRule`, `CountSchedule` | sequenced | In the form, with a `previous*Id` chain; a putaway rule still to come is changed in place; `CountSchedule.blindIndicator` is a Q9 rename. |
| `SalesApprovalPolicy`, `PurchaseApprovalPolicy` | sequenced | Go to `ApprovalPolicy` (M5). |

How the row in effect is found: `EntityLib.active` is the one date test and `EntityLib.rowInEffect` the one choice:
the most specific row by rank, then the one that started last. The sales, purchase, supplier and return policies use
it (`order/ReturnPolicies.js` `rankOf`: category 4, customer group 2, store 1). `facility/WarehousePolicy.js` reads
scope by scope, since a narrower row there sets only some values, and putaway rules and count schedules all apply.

`ProductStoreShippingRate` is `mantle.product.store`'s; its one use here is the rating branch at
`shipment/CarrierServices.xml:1053`. Left to the product read.

### Approvals and decisions (M5, Q4)

**Built (December 15)** on `mantle.approval` ([People 3.5, What is built](People.md#what-is-built)); the table below is the
record of the forms before it. Where the build chose:

- **Purchase.** `PasOrder`, `PasRequest`, `PasAward`, `PasSupplier` and a fifth kind, `PasAgreement` (one kind, one
  entity): an organization with no `PasAgreement` rule approves its agreements by its `PasOrder` rules (the kind's
  `ruleKindEnumId`), and one with no rule of either kind by one purchase approver. A rule is an `ApprovalPolicy` with
  `PurchaseApprovalRule` (category, facility: the most specific rank wins, and both are part of the rule's meaning); a rule's currency fits only its currency, with an amount band or without one; a user
  is `AprUser`, a group `AprGroup`, else `AprPermission` with `PURCHASE_APPROVE`. With rules in effect none of which fits,
  the request is refused as a missing policy; a rule's empty self-approval is the buying policy's. A source is asked as
  itself (`systemRequest`) when it is placed, filed or submitted; its authors (enterer, placers and submitters from the
  audit log, the authors of its current revision as `ApprovalContributor` rows in place of
  `OrderHoldReason.changedByUserIds`) are every step's contributors. A revision supersedes a waiting approval and voids an
  approved one; the gate reads `holds`. `PurchaseApprovalFact` keeps the buying policy row. The supplier's record is its
  profile row in effect.
- **Sales.** `SapQuote` and `SapOrder` on the order, bound to `orderRevision`. A rule is an `ApprovalPolicy` with
  `SalesApprovalRule` (type, discount, floor margin, part of its meaning), all of `sequenceNum` 1, its threshold
  `fromAmount`. The manual-price rule with no quote rule is the kind's default step. Each rule's contributors are the
  quote's owner and its own line authors and editors since the last approval, so one person may decide another rule's
  step. A rule added while an approval waits is asked for at once on the same revision; after a refusal, asking again at
  the same revision asks only the refused rule and the unmet ones, the other rules' approvals standing (the engine's
  `reask`); only the requester's `request#QuoteApproval` asks again, and a decision of a refused approval is refused
  (`REFUSED`), so an approver does not undo a refusal. A permission step goes to its holders who work in the seller as Sales' scope reads it (the hook's `approvers`);
  a `SALES_ALL_ORGANIZATIONS` approver decides through `mayDecide` without being notified. An order meeting no rule gets its approver's decision recorded (`record`), which keeps the sight
  the approver had. `SalesApprovalFact` keeps the order status and the evaluation time. `OrderDecision` and
  `OrderDecisionReason` are gone.
- **Order change.** `OakOrderChange` on the change request, bound to the proposal's revision, decided until
  `orderChangeApprovalDays`; the policy's immediate cancel is a recorded `AdsPolicy` decision; `OrderChangeApprovalFact`
  keeps the order revision and the policy row; apply reads `holds`. Who filed or saved a proposal are contributors
  (`Request.changeSavedByUserIds` is gone). Deciders are the organization's staff.
- **Return.** `RakReturnException` with `ReturnExceptionRequest`; `ServicePolicy.returnExceptionSelfApproval` lifts the
  requester and the enterer, who may otherwise neither approve nor refuse. The rest of `ReturnAuthorizationDecision` is
  `ReturnEvent` (`RdAuthorized`, `RdCancelled`, `RdRemainderClosed`). A return's credit memo is approved as its
  organization approves its invoices ([Accounting 3.5](Accounting.md#35-approvals-and-decisions-m5-q4)).

| What | Subject | Revision | Policy and step | Outcome | Who, when, why | No place in the one model |
|---|---|---|---|---|---|---|
| `OrderDecision` (legacy entity, new use) | `orderId` | `orderRevision`, integer | `salesApprovalPolicyId` with a copy of `ruleTypeEnumId`; empty for the built-in manual-price rule `SarOverride` (`order/SalesApprovals.js:703-704`) | `decisionResultEnumId`: `SdrRequested`, `SdrApproved`, `SdrRefused` | `decisionByUserId`, `decisionByPartyId`, `decisionDate` (the key), `evaluatedDate`, `reasonText`, `invalidatedDate`, `operationKey` | `decisionPurposeEnumId` (`SapQuote`, `SapOrder`) is the approval's kind; `statusId` is the order status at the decision; `approvedAmount` is never written. An `SdrRequested` row is the request, not a decision (`:962-976`): it becomes the `Approval`. |
| `SalesApprovalPolicy` | organization, `purposeEnumId` | | Rules, not steps: every rule the order meets must be approved, in no order (`:698-741`). Match facts: `ruleTypeEnumId`, `thresholdAmount`, `currencyUomId`, `discountPercent`, `floorMarginPercent` | | `approverUserGroupId`, `selfApprovalAllowed` | The four match facts, in an extension keyed by the policy row. |
| `PurchaseApprovalDecision` | `sourceEntityName`, `sourceId` | `sourceRevision`, integer | `approvalPolicyId`, `stepSeqId` (the step's `sequenceNum` as text, `order/PurchaseOrders.js:660`), `policyFromDate` (the buying policy row) | `decisionEnumId`: `PadApproved`, `PadRefused` | `decidedByUserId`, `decidedByPartyId`, `decisionDate`, `reason`, `supersededDate`, `operationKey` | `policyFromDate`, as `purchasePolicyId`, in an extension. |
| `PurchaseApprovalPolicy` | organization, `sourceTypeEnumId` | | Ordered steps by `sequenceNum`, chosen by the most specific band (`order/PurchaseApprovals.js:139-164`): `fromAmount`, `thruAmount`, `currencyUomId`, `productCategoryId`, `facilityId` | | `approverUserId`, `approverUserGroupId`, `quorum`, `selfApprovalAllowed` (three values: Y, N, as the buying policy), `separateApprover`, `expiryDays` | The band, in an extension. `quorum`, `separateApprover` and `expiryDays` have no field in `PeopleApprovalPolicy` and belong in the general policy. |
| `ReturnAuthorizationDecision` | `returnId` | `sourceRevision`, **text**: the latest `lastUpdatedStamp` of the return's rows in milliseconds (`order/ReturnPolicies.js:125-129`) | `returnPolicyId`, `policyFromDate` | `decisionEnumId`: `RdExceptionRequested`, `RdExceptionApproved`, `RdExceptionRefused`; and `RdAuthorized`, `RdCancelled`, `RdRemainderClosed` | `decidedByUserId`, `decidedByPartyId`, `decisionDate`, `reason`, `supersededDate`, `operationKey` | `exceptionText`. Three of the six values are not approvals: an authorization, a cancellation and a closed remainder are events of the return with a reason (`:1243`, `:1314`, `:1411`). Only the exception rows convert; the rest are the return's status history (audit log with its reason) or stay as a return event entity. |
| `ReturnItemBilling` columns | the billing row | | | | `approvedByUserId` (set to the settler for a credit without receipt), `settledByUserId`, `settledDate`, `settlementReason` (`order/ReturnSettlement.js:751-758`) | Approval columns on a document. The approver is always the settler, so no separate approval exists to convert. |
| `OrderHeader.approvedDate` (legacy) | | | | | A date only | Stays. |
| `CreditHoldDecision` (accounting) | `orderId`, `orderPartSeqId`, `orderHoldReasonId` (a `one` relationship to `OrderHoldReason`) | none | none | `decisionEnumId` | `decidedByUserId`, `decidedDate`, `reason`, `expireDate` | `exposureAmount`, `creditLimit`, `currencyUomId`, `customerPartyId`. The hold points back by `sourceId` (`account/Credit.js:321`): two links for one fact. Its mapping is the accounting read's. |
| `SalesQuoteIssue`, `SalesQuoteResponse` | | | | | | Not approvals: an offer as sent, and the customer's answer to it with evidence. They stay. |
| `ServiceAcceptance` | | | | | | Not an approval: the receipt of a service line (quantity, date, acceptor, evidence), written by `order/ServiceAcceptance.js:72`. Stays. |

What the one model must hold that `PeopleApproval` does not: a set of parallel rules beside ordered steps; a quorum;
an approver named as a user or a user group (People names a role and a party); self-approval per step with a
fallback to a domain policy; separation between steps; expiry of a step's approval; and a revision whose type is
settled (integer in two, text in one; a return has no revision counter, so it derives one).

How self-approval is prevented today:

| Approval | Who may not approve | How they are found |
|---|---|---|
| Quote rule | The quote's owner (`OrderPartParty`), whoever asked for the approval at the revision, whoever overrode a named line's price, and whoever changed quantity, price or product of the lines since the last approval | `order/SalesApprovals.js:773-794`; the editors come from the audit log of `OrderItem` (`:678-695`). Allowed when the rule says so (`:788`). |
| Sales order rule | Its owner, enterer and placer | `order/SalesApprovals.js:1197-1219`. |
| Purchase step | Whoever entered the order (`enteredByPartyId`) or placed it (the audit log of `statusId` to `OrderPlaced`), and whoever applied the current revision | `order/PurchaseOrders.js:595-603`; `order/PurchaseApprovals.js:218-221`, `:272-280`. Also a second approval of one step by one user (`:222`) and, with `separateApprover`, an approver of an earlier step (`:223-230`). |
| Return exception | Whoever asked for the exception at the revision or entered the return (first status in the audit log) | `order/ReturnPolicies.js:1057-1066`, `:1093-1099`; allowed by `ServicePolicy.returnExceptionSelfApproval`. |
| Credit without receipt | Nobody else: the settler approves, and only where `PartyAcctgPreference.allowAccountingSelfApproval` is Y | `order/ReturnSettlement.js:619-620`. |

`changedByUserIds` in this domain is one field, `OrderHoldReason.changedByUserIds` (`text-long`). A purchase
revision appends the user who applied it to the Change hold (`order/PurchaseRevisions.js:672-679`); the approval
reads every hold of the order whose `appliedRevision` is the current revision and splits the list
(`order/PurchaseApprovals.js:272-280`). So the hold is used as the record of who authored a revision. Three sources
answer "who authored this revision" here: this list, the audit log, and the requested rows. In the one model that is
`ApprovalContributor` ([People §3.5](People.md)), written by whatever changes the subject.

### Operation keys (M6)

Every retry in this domain is made safe by the receipt, not by the field on the row. `lib.operation` reads
`PostingOperation` by its key and refuses another user, type or request hash (`ledger/EntityLib.js:227-242`);
`lib.complete` creates the receipt in the caller's transaction (`:243-257`); `PostingOperation.operationKey` is the
primary key (`entity/ledger/ReconciliationAndTransactionEntities.xml:505`), so the second of two concurrent calls
fails on it and rolls back. The warehouse postings add a second read after the locks are taken
(`shipment/StockPosting.js:87-92`). The field on the domain row is a pointer back to the receipt.

| Entity | Field and type | Unique index | Receipt and retry | Note |
|---|---|---|---|---|
| `OrderDecision` | `operationKey` `text-short` | No | `SalesQuoteDecide` (`order/SalesApprovals.js:1022-1031`, `:1088`) | The key is optional (`:1022`): without one a retry is stopped only by the rule checks. |
| `PurchaseApprovalDecision` | `operationKey` `text-short` | No | `PurchaseApproval` (`order/PurchaseOrders.js:619-620`, `:700`) | Optional here too; a repeat is `ALREADY_DECIDED` (`order/PurchaseApprovals.js:222`). |
| `ReturnAuthorizationDecision` | `operationKey` `text-short` | No | `ReturnAuthorize` (`order/ReturnPolicies.js:1161-1167`, `:1272`) | Required. |
| `ReturnItemBilling` | `operationKey` `id` | No | `ReturnSettlement` (`order/ReturnSettlement.js:743-745`); refund rows keyed `key-N` (`:854`) | |
| `SalesQuoteIssue` | `operationKey` `text-short` | No | `SalesQuoteSend` under the order's lock (`order/SalesQuoteIssues.js:107`, `:652-653`, `:737`) | |
| `SalesQuoteResponse` | `operationKey` `text-short` | No | `SalesQuoteRespond` (`:919-920`, `:1013`); the customer's page sends `operationId` (`order/SalesPortal.js:68-70`) | |
| `SalesLeadIntake` | `operationKey` `text-short` | **Yes** (`SALES_LINT_OPKEY`), and on the source identity (`SALES_LINT_SOURCE`) | The row is its own receipt (`sales/SalesIntake.js:198-223`) | The one entity here where the index is what makes the retry safe. Sixty characters allowed (`:199`), forty elsewhere. |
| `ShipmentPickException` | `operationKey` `id` | No | The warehouse posting (`shipment/Picking.js:239`) | Holds the stored key (`WH` and a hash of user, type and client key, `shipment/StockPosting.js:54-57`). |
| `ShippingGatewayRequest` | `operationKey` `text-medium` | No | The row is claimed under its lock before the gateway is called (`shipment/Shipping.js:1024-1036`); the request id is the reference the gateway dedupes on | Holds the client's key (`:547`, `:785`), or `pending-<id>-<n>` from the driver (`:1501`): a different value under the same name as the row above. |
| `SupplierPortalResponse` | `operationId` `id` | No (plain index) | Under the order's lock a repeat of the key, or a second submission of the revision, answers the receipt (`order/SupplierPortal.js:212-216`, locks at `:696`, `:731`, `:980`, `:1068`) | |

None found that can race. To settle: one name and one type (`id` fits forty characters; `SalesLeadIntake` allows
sixty); the field always holds the receipt's key or always the client's; and whether the optional key on the two
approval decisions becomes required.

Built (December 16, 4E): the domain rows' `operationKey` is `text-medium`, the caller's key (a back reference);
`ShipmentPickException.operationKey` holds the posting's stored key and is `id-long`. Every keyed create here already
claims a receipt through `lib.operation` or the stock posting's `beginPosting` (`ReturnSettlement.js:742`,
`SalesQuoteIssues.js:682`, `:942`, `Picking.js` through `StockPosting.js:66`). `SalesLeadIntake` keeps its own key and
`SALES_LINT_OPKEY`: it answers alike whoever runs it (Marketing's capture job has no user, an operator reprocesses it), and a
receipt is a user's. Changed-input refusals of the receipt path: `SalesQuoteDrafts.spec.js`, `SalesOrderApproval.spec.js`.

### Queues, tokens and the Mantle reuse items (M7, M8, M9)

- **Queue fields.** `ShippingGatewayRequest` is a retried row: `attemptCount`, `sentDate`, `firstSentDate`,
  `responseDate`. In Q8's set `sentDate` is `lastAttemptDate`. `StoreCheckout.placementTries` is `attemptCount`.
- **Tokens.** `StoreCartAccess.capabilityDigest` (unique) and `recoveryTokenDigest`, `StoreCheckout.returnKeyDigest`
  and `optInCodeDigest` hold only a hash (`order/ShopCart.js:116`, `:214`, `:227`); each has state on its own row and
  stays there. Names go to `*Hash` with the script's renames.
- **Holds.** `OrderHoldReason` and `InvoiceHold` (`entity/account/InvoiceEntities.xml:853-870`) share six fields:
  placed by and date, comment, released by and date, release comment. They differ in the rest. The order hold has a
  type whose `enumCode` is the permission that releases it (`entity/order/OrderEntities.xml:722-740`), a source,
  `returnStatusId`, `appliedRevision` and the user list; the invoice hold has `reviewDate` and a release request
  (who, when, note). One hold entity for both was considered and dropped (M9): six fields in common are not one shape.
  `OrderHoldReason` is named in 25 service files and 23 test files, and one view (`StoreOrderHoldView`).
- **Repeated billing: what order recurrence does today.** A base is an `OrderHeader` in `OrderApproved` with a
  `recurCronExpression`; a scheduled job (`create#RecurringOrders`, `order/OrderServices.xml:2912-2942`) finds every
  such order not paused. A base that a `StoreRecurringContract` names is handed to the Shop's renewal coordinator
  (`:2929-2934`); any other base that is due (`order/SalesRecurrence.js` `occurrenceOf`) is cloned, placed and
  approved in its own transaction, and invoiced when `recurAutoInvoice` is Y. A base marked `OrpRecurringTemplate`
  never reserves, ships or invoices itself. So order recurrence repeats the order, and billing follows the generated
  order; `InvoiceSchedule` repeats the invoice of one order; the Shop contract uses the order base as its template.
  The three do not overlap in data; the design question is which one a product team reaches for.

## 4. Parallel legacy and new models

The first pass names one area here, "order approval": `ProductStoreApprove` and `OrderDecision` (legacy) beside
`SalesApprovalPolicy` (new). Read in the code they are not two models of one thing.

| Entity | Writes | Reads | Does the new side read it | Proposed state |
|---|---|---|---|---|
| `ProductStoreApprove` (with `ProductStoreApproveParam`) | The store admin (`product/StoreAdmin.js:901`); not copied with a store (`:1274`) | `check#OrderPreApprove` calls each registered `OrderValidate` service of the order's store (`order/OrderInfoServices.xml:957-960`); listed at `product/StoreAdmin.js:404` | Sales adds its own warnings to the same check (`order/SalesApprovals.js:1160`), beside it | **Still the record.** It registers validation services that run before automatic approval; it holds no approver and no decision. Not part of M5 or M10. A better name would be `ProductStoreOrderValidation`, a legacy rename with an ETL row: not worth it. |
| `OrderDecision` | Only the new Sales code: a request (`order/SalesApprovals.js:962`), a decision (`:1060`), an order rule decided at approval (`:1290`), invalidation on a later revision (`:1136-1145`) | The same file (`:679`, `:744-748`), and Sales access, where an approver keeps sight of an order they decided (`sales/SalesAccess.js:359`, `:582`, `:596`); two specs. No screen names it. | It is the new side. No Java service ever wrote it (no match in `mantle-usl/service`), and impl-sales records the choice to extend it (`mr-boss/plan/impl-sales.md:6150`, F14 at `:6233`). | **Converted into `Approval` and `ApprovalDecision`, then commented out.** A Java database holds rows only if custom code wrote them; the ETL maps those as decided approvals with no policy. |
| `OrderDecisionReason` | Nothing | Nothing | No | **Commented out.** Its seed enumerations (`OrderDecisionReason`, the two `EnumGroup` rows, `entity/order/OrderEntities.xml:338-350`) go with it. |
| `SalesApprovalPolicy` | `store#SalesApprovalPolicy` (`order/SalesApprovals.js:522-570`) | `rulesOf` (`:413`); named four times in BOSS screens | | Becomes `ApprovalPolicy` rows with a Sales extension (M5). |

The legacy approval itself, `approve#Order` setting `OrderHeader.approvedDate` and the status, is unchanged and is
what every new rule gates.

## 5. Unused entities

Searched for each name as a word in `runtime/components` (services, scripts, screens, templates, data, tests, REST
definitions) and `crates`, and in Moqui Java's `mantle-usl`.

| Entity | Result | Found |
|---|---|---|
| `FacilityGroupMember` | Keep | Preserve the `Facility.groups` relationship and the group's members. |
| `OrderServiceJobRun` | **Unused** | Only its definition. Java: only the release note that added it. |
| `ReturnSystemMessage` | **Unused** | Only its definition. |
| `ShipmentSystemMessage` | **Unused** | Only its definition. |

Others in the domain that nothing writes (the reference check of `delete#Contact`,
`party/ContactBookServices.xml:1174-1213`, names several and is not a use):

| Entity | Found | Proposal |
|---|---|---|
| `PartyCarrierAccount` (legacy, date in key) | Only that check (`:1212`). No Java service. | Comment out, as a nineteenth of Q5's list. |
| `OrderDecisionReason` (legacy) | Nothing | Comment out ([4](#4-parallel-legacy-and-new-models)). |
| `ReturnContactMech` (legacy) | Nothing | Comment out. |
| `OrderItemParty`, `OrderItemFormResponse` | Contact delete check | Keep both extension points under R2. |
| `FacilityGroup`, `FacilityGroupParty` | Visibility spec and contact delete check | Keep with membership periods. |
| `PartyNeed` (legacy) | The contact delete check and a category's delete check (`product/CategoryTree.js:296`) | Comment out. |
| Read but never written by code: `OrderPartTerm` (`clone#Order`, `order/OrderServices.xml:2842`), `ShipmentContactMech` (`other/MapPlaces.js:721`), `FacilityGlAppl` (`other/BudgetServices.xml:95`), `SalesForecastDetail` (`sales/SalesForecasts.js:606`, `:778`: read and checked; its writer was not looked for) | | Keep: filled by data or by an implementer. |
| `SalesForecast.closedAmount`, `pipelineAmount`, `percentOfQuotaForecast`, `percentOfQuotaClosed` (legacy fields) | "Left unwritten" by design (`entity/sales/ForecastEntities.xml:39-41`) | Mark `deprecated` when F3 exists. |

**The test carrier.** `TestCarrierLabel` is the Mantle test carrier's own book of the labels it issued
(`shipment/carrier/TestCarrier.js`, `TestGatewayServices.xml`), so a lookup after a timeout finds something real. Its
gateway config is install data (`data/20-install/Carriers.xml:68-76`) allowed only where a setting says so. It is a
test double's table in the production model, in every database. It is used by the demo and by two specs
(`test/shipment/WarehouseShipping.spec.js`, `test/ext/ShippoGateway.spec.js`), so it cannot move to a test component
without the demo losing its carrier. Proposal: keep, renamed nothing; the user may prefer a `runtime/components/test`
home for the carrier and its entity.

## 6. Fields

### The organization (D1, Q7)

| Header | Has | How the organization is found today | Rule for `organizationPartyId` |
|---|---|---|---|
| `OrderHeader` | One display id and grand total | Access currently depends on parts. | One order per internal seller under a stable group reference. Preserve customer and upstream references. |
| `OrderPart` | Vendor and customer | Sales and Purchasing exclude two internal parties. Generic batch operations allow either permission. | Use the selling organization for a sales order and the internal buyer for an external purchase. Authorize each intercompany action for its side. |
| `ReturnHeader` | `vendorPartyId`, `customerPartyId` | The same test: `orgPartyId = isVendorOrgInternal ? vendorPartyId : customerPartyId` (`order/ReturnServices.xml:59-65`; again at `:464`, `:834`, `:1453`); a customer return's policy and decisions use `header.vendorPartyId` (`order/ReturnPolicies.js:1096`, `:1161`). Filter at `OrganizationFilters.xml:14-15`. | The internal vendor (a customer return), else the internal customer (a supplier return). |
| `Shipment` | Parties, facilities and sources | Starts from one part and can add more. | Preserve dispatch and receipt scope per source. Do not infer all owners from one endpoint. |
| `SalesOpportunity` | `organizationPartyId` (added) | "An audit-logged copy of the effective internal-organization `SalesOpportunityParty` row, kept equal to it" (`entity/sales/NeedAnd...Entities.xml:63-66`) | The column is the record; the `OrgInternal` party row is then redundant and can stop being written. Whether a deal's organization can be changed today was not checked; under the rule it cannot. |
| `SalesForecast`, `SalesPipeline`, the policies, `SalesQuoteIssue`, `SalesLeadIntake`, `OrderDecision`, `PurchaseApprovalDecision`, `ReturnAuthorizationDecision`, `SupplierPortalResponse` | Have it | | An empty `SalesPipeline.organizationPartyId` means "shared by the instance" (`:155-158`): the one place here where empty has a meaning. |
| `StoreCartAccess`, `StoreCheckout` | `productStoreId` | The store's organization | Add it: a checkout is a transactional row. |
| `ShippingGatewayRequest`, `ShipmentPackageLabel`, `ShipmentPickException`, `ServiceAcceptance`, `SalesQuoteResponse`, `OrderHoldReason` | Parent or shipment sources | Through the shipment, facility or order | Copy an unambiguous owner only for a single scope. For shared shipments enforce dispatch, receipt and seller privileges through the affected sources. |

**Split by seller.** Link the orders by a field of their own. `displayId` and `externalId` have nonunique indexes.
`parentOrderId` already represents recurrence and drop shipping (`SalesOrders.js:214`, `DropShip.js:222,532`).

**One order of the group is its lead (R29).** There is no entity for the group. The other sellers' orders point to the
lead.

| | Field | |
|---|---|---|
| `OrderHeader` | `leadOrderId`, indexed, `one` | The lead order. Empty on the lead itself and on an order that was not split. Set when the order is made and never changed. A lead never has one, so the link is one level deep. |
| `Payment` | `isGroupPayment` | Y: for every order of the group, with `orderId` the lead's. Empty: for the order it names alone, the lead included. |

The lead is the order of the seller the shared payment is paid to, else the order with the first part. Its `displayId`
and `externalId` are the number the customer sees and an outside system's reference for the orders together. Customer
and currency are the same on every order of a group. The group's total is the sum of its orders and is not stored. A
clone, a recurrence and a drop-ship purchase order do not copy `leadOrderId`, which is not `parentOrderId`.

**What the lead must not give away.** The other sellers need three facts of it: the customer's number, what is left of
the shared payment and whether that money is captured. One service answers them, and it answers the same way to every
seller. A sibling's seller does not get to read the lead's lines, amounts, notes or parts through the link, and the
lead's seller does not get to read the siblings'.

**A cancelled lead stays the anchor (R29).** It keeps its number, its place as the lead and the shared payment. Its
cancel releases only the money that its own lines needed. A shared payment is voided or refunded when no order of the
group still needs it, so whatever voids the payments of a cancelled order asks for the open siblings first. A lead with
siblings is not deleted. Test the lead cancelled first, a sibling cancelled first, and all of them.

Every reader of an order's payments must also take the lead's shared ones. They find by `orderId` today:

- `apply#OrderPaymentsToInvoice` (`account/PaymentServices.xml:1039–1077`), the order's payment totals and approval
  (`:1656–1743`), and the single-payment paths at `:101`, `:400` and `:543`.
- `order/StoreOperations.js:241`, `:440`, `order/SalesOrders.js:800`, `order/OrderChanges.js:1364`,
  `order/ShopCart.js:138`, `order/DropShip.js:831` and `order/PurchaseBills.js:30`.

One function answers "the payments of this order, with what is left of each", and they all call it. On the lead it
says what of a shared payment is spoken for by the siblings, so the lead does not read all of it as its own.

**Capture of a shared payment is per shipment (R30).** `apply#OrderPaymentsToInvoice` captures the whole authorization
at the first invoice today (`:1068–1074`), which takes the money for goods another seller has not shipped. For a
shared payment:

- Where the gateway allows several captures of one authorization, capture the amount applied to the invoice. The code's
  own note says what is missing: a payment captured in part reads as captured whole. Keep each capture as a gateway
  response with its amount, and derive what is captured from them. A payment stays open for capture until its amount is
  reached or its authorization ends.
- Where it allows one, capture in full at the first shipment. The rest is unapplied credit on the shared payment until
  the other seller invoices.
- An authorization that expires with part uncaptured is authorized again for the rest. A refusal holds the order that
  needed it and tells its seller, and does not touch the goods already paid for.

Whether the gateway allows it is a typed setting on the gateway's configuration. An order that was not split keeps
today's capture. Test two captures, a retry of one, an expiry between them, and a refund after the second.

Keep parts for different customers of one seller with independent credit holds (`AccountingCredit.spec.js:377–410`).
Keep the all-parts visibility guard in `CustomerOrders.js:52–67`. Check both organization filters, direct detail
reads, and the permissions in `OrderServices.xml:1588–1606`, `SalesOrders.js:79–83` and `PurchaseOrders.js:83–113`.
The filters today are on `OrderPart`, whose vendor and customer they compare. `OrderHeader.organizationPartyId` gets
one of its own, since a filter applies only to the entity it names.

Keep the shared payment balance on the lead's shared payment (R26). Preserve explicit allocations and applications.
Serialize consumption by locking the payment, and count each invoice application once. An application to the seller
that did not receive the payment posts due-to and due-from ([Accounting
§6.1](Accounting.md#61-the-organization-d1-q7)). A $30 payment on a $60/$40 split stays available once. Applying $20
leaves $10 across both sellers. Reverse only the specific application. Cancel one order without cancelling another or
releasing its allocated funds.

Prorate unassigned shared discounts and charges by eligible line value. Use currency precision and a
deterministic residual rule, for example largest remainder with stable source line order for ties.
A shared $10 discount splits $6/$4. Preserve allocated amounts for returns. Flag ambiguous ownership
or a zero allocation basis during migration. Keep the original authorization (`PaymentServices.xml:1039–1077`).

**Shipment sources.** `ShipmentServices.xml:602–614,700–725` allows additional parts. Check route and consignee
compatibility. Keep each source line's seller, order, part, item, quantity, stock owner and dispatch and
receipt responsibilities. Enforce access by source even on a shared shipment. Resolve bill-to and book
date per source (`ShipmentInfoServices.xml:841–868`,
`account/InvoiceServices.xml:1245–1310`). Preserve one consolidated shipment without multiplying labels or
issuances. Preserve both drop-ship records even with identical tracking (`DropShip.spec.js:418–440`).
Warehouse transfers still require a common owner (`shipment/Transfers.js:110–119`).

**Approval scope.** A quote's free-line notice covers only its named steps. A later discount rule still blocks
release until separately satisfied (`SalesQuoteApprovals.spec.js:503–539`). Keep rule-specific line authors,
revision, price basis and relevant cost evidence private. Verify current eligibility and unexpired distinct votes
for purchase approvals. See [People](People.md) for step identity.

### Lists of ids in text (D2)

| Field | Read | Replacement |
|---|---|---|
| `ReturnPolicy.allowedReasonEnumIds`, `allowedResponseEnumIds` (`text-medium`) | Split and read whole (`order/ReturnPolicies.js:225-226`, `:311-312`, `:511-516`) | Enumeration values read as a whole: may stay, as `text-long`. At 255 characters about twenty reason ids fit, and an organization can add reasons. Built (December 16): `text-long`. |
| `OrderHoldReason.changedByUserIds` (`text-long`) | Split (`order/PurchaseApprovals.js:277-279`), appended (`order/PurchaseRevisions.js:672-679`) | The author join of M5. |

### JSON holding record ids (D3)

| Field | Holds | Becomes rows? |
|---|---|---|
| `StoreCheckout.snapshotJson` (`text-long`) | The order id and revision, each line's `orderItemSeqId`, `productId`, quantity and price, `carrierPartyId`, `shipmentMethodEnumId`, `shippingContactMechId`, the total (`order/ShopCheckout.js:1186-1205`); hashed into `snapshotHash` | No: it is the frozen evidence of what was charged, compared by its hash. `text-very-long`: a line is about 150 characters, so a bounded column fails on a large cart. A party or product merge will not reach the ids in it; the migration has no legacy rows. |
| `StoreCheckout.policyJson` (`text-long`) | A copy of the store's checkout settings when the checkout began (`order/ShopCheckout.js:171-174`, `:673`; the fields at `product/StoreCheckout.js:32-39`), one of them an id (`supportQueueId`) | No: a copy for the record (D5), not rules. `text-very-long` and a version in it. |
| `StoreCheckout.reviewJson`, `optInsJson` (`text-long`) | What changed at the last freeze; the opt-ins chosen and their outcomes (`public/StoreTopics.js:166`, `:366`, `:381`) | No. `text-very-long`. |
| `SupplierPortalResponse.dataJson`, `resultJson` | What the supplier entered; the receipt shown | No. Already `text-very-long`. |

### Derived values on an edited row (D4)

| Field | Written by | Proposal |
|---|---|---|
| `OrderHeader.grandTotal`, `remainingSubTotal`, `OrderPart.partTotal` (legacy) | The order services, in the writer's transaction | Keep. |
| `OrderHeader.lastOrderedDate`, `recurFailureDate`, `recurFailureMessage` | The recurrence job, on an audited order row | Move with `OrderRecurrence` (K5). |
| `FacilityLocation.lastCountDate`, `ProductFacility.lastCountDate` | `post#Count` (`entity/facility/FacilityExtensions.xml:32-40`) | `ProductFacility` is an audited reorder rule with a `changeReason`: the stamp belongs in a companion or is read from the last posted count. Decided (R36): `ProductFacility`'s is read from the last posted count and the field goes. `FacilityLocation`'s stays. |
| `StoreCartAccess.lastActivityDate`, `StoreCheckout.placementTries` | The shopper's actions; the placement | Keep: the row exists for this state. |
| `SalesQuoteIssue.contentLocation` | A copy of its `OrderContent`'s location (`entity/sales/NeedAnd...Entities.xml:448-450`) | Keep: read without the content entity by design. |

### Lifecycle or classification

| Field | Is | Proposal |
|---|---|---|
| `SupplierPortalResponse.state` (`id`; `draft`, `submitted`) | A lifecycle of two values, compared as strings (`order/SupplierPortal.js:212-226`, `:549`, `:716`) | `statusId` to a `StatusItem`, or since a draft is replaced by its submission, `submittedDate` alone says it. The second is simpler. |
| `SupplierPortalResponse.responseKind` (`id`; `QuoteResponse`, `OrderAcknowledgement`, `DeliveryReport`) | A class the code owns | `responseKindCode`. |
| `SupplierPortalResponse.late` | A flag | A bare word is allowed by Q9; leave. |
| `WarehousePolicy.policyType` | A class the code owns | `policyTypeCode` (K2). |
| `OrderItem.priceSource` | A class the code owns, with open values a service may add (`...Extensions.xml:184-187`) | `priceSourceCode`. |
| `ShipmentPackageRouteSeg.trackingStatusEnumId`, `returnTrackingStatusEnumId` (legacy) | A lifecycle kept as an enumeration | Legacy: keeps its name. |
| `OrderPart.acknowledgementEnumId`, `OrderDecision.decisionResultEnumId`, `SalesLeadIntake.outcomeEnumId`, `ShipmentPickException.resolutionEnumId` | Classifications (an outcome recorded once) | Right as enumerations. |
| `SalesOpportunity.statusId`, `StoreCheckout.statusId`, `ShippingGatewayRequest.statusId` | Lifecycles on `StatusItem` | Right. |
| `SalesPipeline.defaultFlag`, `SalesOpportunityStage.foldFlag` | Flags with the suffix | Renamed by the script (`isDefault`, `isFolded`); the second is on a legacy entity but is a new field. |

## 7. The migration map

| Java entity and key | MR entity and key | How a row maps |
|---|---|---|
| `FacilityContactMech`, `FacilityParty`, `FacilityGroupMember` | Period ids | Map the full old keys including start, role or purpose and keep each interval. |
| `SalesOpportunityParty [salesOpportunityId, partyId, roleTypeId, fromDate]` | `[salesOpportunityPartyId]` | One to one; persist the assigned id in the source key map. |
| `OrderServiceJobRun`, `ReturnSystemMessage`, `ShipmentSystemMessage`, `PartyCarrierAccount`, `ReturnContactMech`, `PartyNeed` | Retire | Count excluded rows. Retain the group and item extensions in §5. |
| `OrderDecision [orderId, decisionDate]` | `Approval`, historical step and decision | Keep party, date, status and approved amount. Preserve missing revision and policy as unknown. Resolve seller scope before attaching. |
| `OrderDecisionReason` | Retire | Preserve the source reason and its description on the mapped decision. Flag unmatched reasons. |
| `OrderNote [orderId, noteDate]` | `CommunicationEvent` with `OrderCommunicationEvent`, the order's own join, which `link#CommunicationEventRecord` writes and the unlink removes (`party/CommunicationServices.xml:3348`, `:3391`) | `noteText` to the body, `noteDate` to the entry date, `userId` to the author's party, `internalNote` to the event's audience (R12). |
| `FacilityNote [facilityId, noteDate]` | `CommunicationEvent` with `CommunicationEventRecord` on `mantle.facility.Facility`, which has no join of its own | `noteText`, `noteDate`, `userId`; internal. |
| `FacilityContent [facilityContentId]` | `RecordContent` | `recordEntityName` `mantle.facility.Facility`, `recordId` the facility; `facilityContentTypeEnumId` to `contentTypeEnumId`; allocate and map the new id to avoid collisions. |
| `OrderHeader.recurCronExpression`, `lastOrderedDate`, `recurAutoInvoice` | `OrderRecurrence [orderId]` | A row for each order with a `recurCronExpression`; the three fields copied. |
| `ShipmentPackageRouteSeg` by shipment, package and route segment | Segment plus `ShipmentPackageLabel` | Map each populated issuance by source key and direction. Preserve tracking, gateway ids, amounts, refund status and image variants. Distinguish a manual tracking code from an issued label. Flag missing evidence and never purchase a label during import. |
| `ReturnParty` where supplied by an extension | `returnPartyId` | Map the complete role key including start. Preserve end dates and references across reassignment. |
| `OrderHeader`, parts and items | Seller orders linked by `leadOrderId` where there is more than one seller | The lead keeps the Java order's `orderId`, `displayId`, `externalId` and payments. It is the order of the seller the payments went to, else the one with the first part. A payment of the whole order gets `isGroupPayment` Y, and one that names a part goes to that part's order. Map by source order, seller and old part or line. Rewrite billing, returns, content, approvals, allocations and shipment sources. Resolve ambiguous header links explicitly. |
| `ReturnHeader`, `Shipment` | Scope per §6 | Check original order links, owner and actual movement. Preserve separate sales and purchase histories. |
| `ProductStoreApprove`, `OrderContent`, `ShipmentContent`, `ShipmentPackageRouteSeg`, `ReturnItemBilling` | Preserve source facts | Remap affected references, preserve issued files and distinguish first observation from original evidence (§6, M1). |

## 8. Size of the work

Re-estimate seller splits, common references, part allocations, source-line access and carrier retries.
The original file counts below measure references and include paths already fixed where noted.

Files that name the entities or fields of each change, outside the definitions and the plans (a name match, so an
upper bound for the common words).

| Change | Entities | Service and script | Screen and template | Data | Test |
|---|---|---|---|---|---|
| Dated association keys (`FacilityContactMech`, `FacilityParty`, `FacilityFeature`, `SalesOpportunityParty`, `SalesLeadSourceBinding`, `ReturnParty`) | 6, and 8 views | 45 | 2 | 5 | 28 |
| Label extraction | Segment plus issuance rows | Recount gateway, tracking and refund callers | Printing and returns | Map both directions | Reprint, refund, replacement, carrier change |
| Settings keys (`PurchasePolicy`, `WarehousePolicy`) | 2 | 42 | 5 | 4 | 30 |
| Approvals (`OrderDecision`, `OrderDecisionReason`, the two policies, the two other decisions) | 6 | 24 | 4 | 2 | 12 |
| Notes (`OrderNote`, `FacilityNote`) | 2 | 18 | 5 | 0 | 10 |
| Content (`ReturnContent`, `SalesOpportunityContent`, `FacilityContent`) | 3 | 10 | 3 | 0 | 5 |
| Key names (six entities) | 6 | 39 | 3 | 1 | 48 |
| `OrderRecurrence` (12 fields on the base) | 1 new | 13 | 7 | 0 | 10 |
| Unused entities commented out | 5 to 11 | 1 (the contact delete check) | 0 | 0 | 1 |
| Organization scope | Re-estimate grouping, allocations, ownership and source joins | Include shared payment lookup and cancellation | Portal and order lists | Both filter sets | Mixed seller, hold, transfer and drop ship |

## 9. Corrections to the first pass

1. **"Order approval" is not a parallel model** (M10). `ProductStoreApprove` registers per-store validation
   services (`entity/product/StoreEntities.xml:155-160`), not approval rules, and stays. `OrderDecision` was written
   by no Java service; all of its 16 service mentions are the port's Sales approvals. The row leaves M10 and its
   content is in M5.
2. **`OrderDecision` as "the target of a `one` relationship"** (K1): only from `OrderDecisionReason`, which nothing
   writes.
3. **`SalesOpportunityParty` needs periods.** Two reports read past assignments.
4. **`PartyCarrierAccount` is unused** and is missing from the list of eighteen; seven more legacy entities here
   have no writer ([5](#5-unused-entities)).
5. **`OrderHeader` has twelve `recur*` fields, not eleven**, plus `lastOrderedDate`; one of the twelve
   (`recurOccurrenceDate`) is a fact of the generated order, not of the base.
6. **`ReturnAuthorizationDecision` is not only an approval** (M5): three of its six decision values are events of
   the return.
7. **Holds are not "one shape"** (M9): six shared fields; the order hold's type carries the releasing permission and
   the invoice hold has a release request.
8. **Operation keys** (M6): "each either relies on a receipt entity or can race" resolves here to the receipt in
   every case but `SalesLeadIntake`, which has its unique index. What the first pass could not see: the same field
   name holds the stored key on one entity and the client's key on another, and the key is optional on two decisions.
9. **`StoreCheckout.policyJson`** (D3) is listed with JSON rules that name records. It is a copy of settings taken
   when the checkout began, with one id in it; `snapshotJson` is the one with record ids, and it is frozen evidence.
10. **`FacilityGroupMember` is not free to remove alone**: `Facility` has a relationship to it, and its group
    entities become empty shells.
11. **M4's count of `expectedFromDate`**: not in the first pass at all. The date of a settings row is also its
    concurrency token in services and screens, which is the larger part of the cost of moving those keys.

Not checked in this read: the views in `entity/order/OrderViews.xml`, `ReturnViews.xml`, `SalesViews.xml` and
`ShipmentAndCarrierViews.xml` line by line (only which views join a changed entity, by script); the legacy shipment
entities' fields (`ShipmentRouteSegment`, `ShipmentItemSource`) beyond their keys; the screens of `mr-pass`; whether
`SalesOpportunity.organizationPartyId` can change; the bound of `text-long` in the type dictionary; the Java
definitions field by field (the parsed model's comparison was used).
