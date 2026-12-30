# Moqui Java Migration Notes

Notes for moving a Moqui Java deployment, or a component written for it, to MR Moqui. This guide covers names,
locations and [moving a Java database](#moving-a-moqui-java-database). The rest is documented elsewhere:

- The deliberate redesigns (JavaScript for scripts and templates, SearchFacade, html-print, database cluster
  coordination and sessions, keys as configuration): the root [README](../../README.md#significant-redesigns).
- Smaller deliberate differences inside ported features: [Parity-Diffs](../../plans/Parity-Diffs.md). Features left out
  on purpose: [Parity-Mapping, Excluded on purpose](../../plans/Parity-Mapping.md#excluded-on-purpose).
- Converting a component's Groovy to JavaScript (`moqui convert --groovy`, `moqui lint --groovy`, hand ports): the Mantle
  record in [ConvertProcess](../../plans/archive/ConvertProcess.md) and the Marble one in
  [MarbleERPMigration](../../plans/archive/MarbleERPMigration.md). Each converted component keeps its own
  `MIGRATION-STATUS.md`.
- The JavaScript API a ported script calls, with what differs from Java's and what is not available:
  [JS-Core-API](JS-Core-API.md#differences-from-moqui-java) for `ec.*` and [JS-Globals](JS-Globals.md) for the helper
  classes; the Groovy idioms that do not carry over: [JS-XML-Actions](JS-XML-Actions.md#groovy-that-does-not-carry-over).
- A component's native Rust code, which takes the place of a Gradle build and jars: [Native-Components](Native-Components.md).
- `./moq` in place of the Gradle tasks: [Build and Test](../Build-Test.md).

## Component and repository renames

The Java components that MR Moqui has ported were first forked under `mr-`/`Mr` names and kept their Java
component.xml names. On 2026-10-25 they were renamed and merged so that each repository, its directory under
`runtime/components/addon`, and its component.xml name are the same:

| Moqui Java component(s) | Fork repositories (until 2026-10-25) | MR Moqui component and repository |
|---|---|---|
| `mantle-udm` + `mantle-usl` | `mr-mantle-udm` + `mr-mantle-usl` | `mr-mantle` |
| `SimpleScreens` + `MarbleERP` | `MrSimpleScreens` + `MrMarbleERP` | `mr-marble` |
| (none; new) | `ironstone-boss` | `mr-boss` (the IronStone BOSS application) |

`mr-mantle` is the renamed `mr-mantle-usl` repository with `mr-mantle-udm` merged in. `mr-marble` is the renamed
`MrSimpleScreens` repository with `MrMarbleERP` merged in. Both merges keep the commit history of the two repositories
(`git log --follow` works on the merged-in files, whose paths did not change). The two merged-in repositories are
retired. On GitHub the renamed repositories redirect from their old names. The framework repository is `mr-moqui`.

### What changes in a component that uses them

- **`depends-on`**: `mantle-udm` and `mantle-usl` become one `<depends-on name="mr-mantle"/>`. `SimpleScreens` and
  `MarbleERP` become `<depends-on name="mr-marble"/>`.
- **Locations**: `component://mantle-udm/…` and `component://mantle-usl/…` become `component://mr-mantle/…`. The two
  had no paths in common, so the rest of the location is unchanged. `component://SimpleScreens/…` and
  `component://MarbleERP/…` become `component://mr-marble/…`, as in
  `component://mr-marble/screen/SimpleScreens/Order/FindOrder.xml`. This applies wherever a location is written: screen
  `location` and `extends` attributes, `subscreens-item`, `include-screen`, `widget-template-include`, form
  `extends`, script and template locations, and data files.
- **Component names in commands and files**: `./moq component-get mr-mantle mr-marble mr-boss`, `./moq test mr-mantle
  mr-marble`, `moqui load components=mr-mantle`, a `myaddons.xml` entry, and the `components` of a
  `test/client/suite.js` server.
- **Test dependencies**: a spec that needed `mantle-usl` and `SimpleScreens` selected together now needs `mr-mantle` and
  `mr-marble`. One component, `mr-mantle`, now covers what took two selections before.
- **Vendor screens**: Marble no longer has the Simple Screens `Vendor` screens; keep internal organizations in Party.
- **A null in a `parameter-map`** takes the parameter off a link. Moqui Java ignores it, so there the link has what the page has under
  that name. A screen that relies on this names the page's own: `asset?.facilityId ?? facilityId`
  ([What a link carries](JS-Screen-Scripts.md#widget-expressions)).

### What stays the same

These are names inside the components, not component names:

- **Screen paths and mounts.** The Simple Screens tree is still `screen/SimpleScreens/` with its root
  `SimpleScreens.xml`. The test mount is `/apps/SimpleScreens`. Marble ERP is still `/apps/marble` and `/qapps/marble`,
  and My Account is still `/apps/my`.
- **Data and security IDs.** These include the artifact groups `SimpleScreensAccounting`, `SimpleScreensOrder` and the
  rest, the `MarbleErp*` records, and the setup file `SimpleScreensSetupData.xml` (Marble's is now `ZmeMarbleErpSetupData.xml`, so that it loads after the Simple Screens artifact groups it uses).
- **Entities and services.** These are `mantle.*` entities and services, and the `ironstone.*` services of mr-boss.
  The exception is the services of particular external systems, now in `service/mantle/ext/`: the NACHA, Positive
  Pay, BAI and OFX services are `mantle.ext.account.NachaServices` (and `PositivePayServices`, `BaiServices`,
  `OfxServices`) instead of `mantle.account.*`, and the Google Maps services are
  `mantle.ext.party.GooglePartyServices` instead of `mantle.party.GooglePartyServices`.
- **Spec names.** For example, `SimpleScreensRender` is still `SimpleScreensRender`.

### Existing databases

Some records hold component locations, so a database loaded before the rename still names the old components. Examples:

- `moqui.security.ArtifactGroupMember.artifactName`
- `moqui.screen.ScreenDocument.screenLocation`
- `moqui.screen.SubscreensItem.subscreenLocation`
- `moqui.basic.email.EmailTemplate` screen locations
- any location your own data stores

On a development or test database, run `./moq clean-db` and load again. On a database worth keeping, update the
location prefixes with SQL, as in this example:

```sql
UPDATE artifact_group_member
   SET artifact_name = regexp_replace(artifact_name, '^component://(SimpleScreens|MarbleERP)/', 'component://mr-marble/')
 WHERE artifact_name ~ '^component://(SimpleScreens|MarbleERP)/';
UPDATE artifact_group_member
   SET artifact_name = regexp_replace(artifact_name, '^component://mantle-u(sl|dm)/', 'component://mr-mantle/')
 WHERE artifact_name ~ '^component://mantle-u(sl|dm)/';
```

Use the same kind of update for `component://ironstone-boss/` to `component://mr-boss/`, and run it on each table and
column that holds a location. Then clear the caches (or restart).

A database moved from Moqui Java also keeps its `artifact_hit` and `artifact_hit_bin` tables. They are no longer
entities here: OpenTelemetry spans and metrics replace them ([Monitoring](../tools/Monitoring.md)). The tables are left as they
are, unused. Once you no longer need the old rows, and after a backup, drop them:

```sql
DROP TABLE IF EXISTS artifact_hit;
DROP TABLE IF EXISTS artifact_hit_bin;
```

The old `clean_ArtifactData_daily` and `clean_ElasticSearch*Messages_daily` job registrations are paused at start;
their past runs stay.

**Use a fresh target for changed keys.** The startup table check cannot replace a primary key. Freeze a Java
snapshot, seed an isolated MR database and use the [offline import sets](../tools/Database.md#the-java-import-sets)
for the tables they cover, in the order given there ([Moving a Moqui Java database](#moving-a-moqui-java-database)).
Keep the original database and the private key map. Stage other source dialects on PostgreSQL. An MR Moqui database made before 0.1.0 is not upgraded in place: it is cleaned and loaded again.

For `UserGroupMember` and `UserGroupPermission`, the new keys are `userGroupMemberId` and
`userGroupPermissionId`. The `java-grants` set maps each old group, subject and exact start to a period ID.
Use that ID for corrections and removals. Preserve separate scheduled periods and returns after a gap.
Look up each imported audit row by its original key through the journal. A historical subject with no
matching grant retains its own identity without granting access.

Some Java entities changed key or left the model (plans/archive/Data-Model-Review.md, section 11):

- `UserLoginHistory` is keyed by `userLoginHistoryId`, not `[userId, fromDate]`, on which two logins of a user in one
  millisecond met. Before the first start, rename the table, and after it copy the rows back with ids, as the upgrade
  steps of [Run-Deploy](../Run-Deploy.md) show.
- `UserPasswordHistory`, `EntitySyncHistory` and `SystemMessageError` now use `userPasswordHistoryId`,
  `entitySyncHistoryId` and `systemMessageErrorId`. The owner and date remain searchable, and several events can share
  them. After loading the referenced syncs, statuses and messages, run `import-snapshot --set java-events` with its
  own journal. Each Java owner and precise timestamp pair maps to a stable id within that table, including when
  two timestamps round to the same millisecond. Protect both databases as credential stores. Password verifiers and
  salts stay out of the journal. MR Moqui's `DeployedComponentHistory` uses `deployedComponentHistoryId` and has no
  Java source table.
- `ScreenPathAlias` uses `screenPathAliasId`. The `java-aliases` set keeps each path and its dates, including
  gaps, returns and scheduled redirects. Edit dates by ID. When redirects overlap, the latest active start wins.
  Check the target screen paths for any site-specific route changes before use.
- `PhoneNumberUser`, `AgentPresenterDirector` and `EmailAccountUser` are specific to MR Moqui and have no Java
  source tables. For earlier MR data, assign a stable `phoneNumberUserId`, `agentPresenterDirectorId` or
  `emailAccountUserId` to each original number, session or account with its user and start date. Keep the end date,
  permission and known grantor. Review overlapping grants before loading. Correct dates or permissions by ID
  and give each regrant a new ID.
- `GlAccountTypePartyDefault` is retired: Java's posting defaults screen wrote it and no posting read it. Its table is
  left as it is, unused.
- The legacy entities nothing wrote are retired ([Unwritten-Legacy](../../plans/archive/data-model-review/Unwritten-Legacy.md)):
  among them `BillingAccount`, `GiftCard`, `PayPalAccount`, `GlReconciliation`, `PaymentFraudEvidence`, the
  `ProductParameter` and `ProductClass*` families, `ProductGeo`, `ProductionEstimate`, `PartyNeed`, `UomGroupMember`,
  `EntitySyncRemove` and `moqui.olap`. Their tables are left as they are, and the import report counts their rows. The
  fields that named them keep their values as text; `billingAccountId` and `productParameterSetId` are deprecated.
- `ProductDimension` and `ProductDimensionType` are retired for `ProductUomDimension` and the framework's
  `UomDimensionType`, whose ids are the twelve legacy types. `import-snapshot --set java-product-dimensions` converts the
  rows; one with another value or unit than the product's unit dimension of that type fails for review.
- A legacy manufacturing BOM (`ProductAssoc` of type `PatMfgBom` on a product that is not a kit) stays as association
  history. `import-snapshot --set java-boms` makes the draft `ProductBom` of each product whose lines convert cleanly;
  the product's BOM import action takes the rest, and a BOM whose import is not complete is not released.

Records also name the services moved to `mantle.ext.*`: `moqui.service.message.SystemMessageType.consumeServiceName`
(the NACHA return, BAI and OFX message types) and `moqui.service.job.ServiceJob.serviceName` (the NACHA file and
Positive Pay jobs). Reload the data that defines them, or update the names with SQL as for locations above, for
example `regexp_replace(consume_service_name, '^mantle\.account\.(Nacha|PositivePay|Bai|Ofx)Services\.',
'mantle.ext.account.\1Services.')`.

## Moving a Moqui Java database

A Moqui Java production database (mantle-udm and mantle-usl, SimpleScreens and MarbleERP) cannot be upgraded in place.
Many keys changed: dated associations got a period ID, match tables got a sequenced ID, and some entities merged or left
the model. The startup table check cannot replace a primary key. Freeze the Java database instead, seed a clean MR
target and run the [Java import sets](../tools/Database.md#the-java-import-sets) into it
([R23](../../plans/archive/Data-Model-Review.md#8-decisions)). Each set has its own private journal and a reason for every row it
does not write. Rehearse the whole import first with `./moq import-rehearsal`
([The import rehearsal](../tools/Database.md#the-import-rehearsal)). Its `report.md` gives every source table's
disposition: `mapped`, `convert`, `exclude` or `review`.

The sets run in the order of the registry (`crates/moqui-tools/src/etl/snapshot/registry.rs`), which
`moqui help import-snapshot` prints. `java-sequences` runs first and `java-audit` runs last. An MR Moqui database made
before 0.1.0 is not imported. It is cleaned and loaded again
([R28](../../plans/archive/Data-Model-Review.md#8-decisions)). A Java database on another dialect than PostgreSQL is first copied
to a PostgreSQL staging database, and the import reads that copy (R37). A change of a key after the import makes the target
again from the same snapshot.

**IDs across imports.** A source row gets the same ID in every import, of the same snapshot or a later one, without the
earlier journals: each set keeps the Java ID where the record keeps its key, and makes every other ID from the Java key
alone, `JAVA_` with two letters of its kind and 128 bits of a SHA-256 of the mapping and the key (`JAVA_PD_` for a period,
`crates/moqui-tools/src/etl/snapshot/shared.rs`), never from a sequence; only the synthetic `java-proof` set allocates
sequenced IDs. A journal belongs to its snapshot and its set's revision (`journal.rs` refuses another), so its key map
does not carry to a new snapshot: an import of a new snapshot starts a new journal for each set with `--create`. Within
one snapshot the journals are kept between imports (a resume, a second target, `java-audit`'s `--key-maps`): they hold
each row's outcome, the resume point and the key map `java-audit` reads.

### What converts

The domain files' migration maps hold the detail. Each entry below names the Java tables, what they become and the set
that converts them.

**Security and history** ([Framework-Core §7](../../plans/archive/data-model-review/Framework-Core.md#7-the-migration-map))

- `user_group_member` and `user_group_permission`, with their `entity_audit_log` rows, take one period ID for each interval
  (`userGroupMemberId`, `userGroupPermissionId`, [K1](../../plans/archive/Data-Model-Review.md#k1-a-date-in-the-key-115-entities-79-legacy-36-new)).
  Overlapping periods combine. Gaps and scheduled returns stay separate. A seed override matches the installed grant.
  Set: `java-grants`.
- `user_password_history`, `entity_sync_history` and `system_message_error` take an ID for each owner and exact time.
  Set: `java-events`.
- `screen_path_alias` takes a `screenPathAliasId` for each period, so gaps and scheduled redirects are kept. Set:
  `java-aliases`.

**Party and contacts** ([Party §7](../../plans/archive/data-model-review/Party.md#7-the-migration-map),
[Order §7](../../plans/archive/data-model-review/Order.md#7-the-migration-map))

- `party_contact_mech` takes a `partyContactMechId` for each period. Set: `java-party-contacts`. A Java address's
  `allowSolicitation` becomes `PartyConsent` (#26). Set: `java-contact-consent`. An `N` is one global withdrawal of the
  marketing purpose. A `Y` is never a grant.
- `party_classification_appl` keeps every interval for as-of pricing. Set: `java-classifications`.
- `party_identification`, `asset_identification`, `product_identification` and `product_other_identification` take an ID
  for each row ([K2](../../plans/archive/Data-Model-Review.md#k2-a-match-dimension-in-the-key)). The other identifications go into
  `ProductIdentification` with `isOther` Y. A party's `idValue` is opened with the Java key and sealed again under its new
  ID. Set: `java-identifications`.
- `party_badge_scan` and `party_dimension` take generated IDs (set: `java-party-facts`). `party_geo_point` is converted by
  `java-party-points`.
- `facility_contact_mech`, `facility_group_member` and `facility_party` take period IDs. Set: `java-facility-links`.
- `request_party`, `requirement_party`, `sales_opportunity_party`, `gl_account_category_member` and `tax_authority_party`
  take period IDs. Set: `java-business-roles`.

**Product, catalog, store and prices** ([Product §7](../../plans/archive/data-model-review/Product.md#7-the-migration-map))

- Category members, rollups and feature groups convert with `java-catalog-links`. The store, store group and product
  parties, facilities, features and subscription resources convert with `java-store-links`. Each period gets its own ID
  and keeps its dates.
- `product_assoc`, `product_store_category` and `product_store_product` convert with `java-merchandising`. A store product's
  `fromDate` is the Java row's stamp.
- Manufacturing BOM rows (`PatMfgBom`) in effect at the cutoff become a draft `ProductBom` for each product whose lines
  convert cleanly. The rows also stay as `ProductAssoc` history. Set: `java-boms`.
- `product_store_setting` and `product_store_email` take an ID for each row. Set: `java-store-policies`.
- `product_dimension` becomes `ProductUomDimension`, whose type is the `UomDimensionType` with the same ID (#43). Set:
  `java-product-dimensions`.
- `product_price`, `product_price_modify` and `product_price_modify_parameter` keep their IDs, and the price rules check
  them. Set: `java-prices`.
- `uom_conversion` keeps its IDs. Each factor becomes a decimal of 12 places. Set: `java-rates`.

**Orders, shipments and returns** ([Order §7](../../plans/archive/data-model-review/Order.md#7-the-migration-map),
[D1](../../plans/archive/Data-Model-Review.md#d1-the-organization-on-the-row-q7-r1))

- `java-shipments` converts shipments, their items, route segments and packages. Each label a segment holds becomes a
  `ShipmentPackageLabel` issuance. A label is marked refunded where the gateway's refund succeeded. `java-shipment-work`
  fills in the shipments' work efforts after `java-owners`.
- `java-orders` splits an order by internal seller. The lead order keeps the Java `orderId`, `displayId`, `externalId` and
  payments. Lines and parts round as Java did, and the sellers' totals must add up to Java's grand total. A recurring
  order's cadence, last order and auto-invoice move to `OrderRecurrence` (K5) on the lead.
- `java-owners` (with `--owner-as-of`) fills `organizationPartyId` on requests, requirements, work efforts, returns,
  budgets, tax statements, counts, asset issuances, receipts and details, subscriptions and product reviews. It works from
  the role evidence at the frozen instant.
- `order_decision` (with its reasons) and `budget_review` become approvals with one imported step and decision
  ([M5](../../plans/archive/Data-Model-Review.md#m5-one-approval-model-mantleapproval-q4-r4-r14)). They have no revision, so none
  of them holds at an action. Set: `java-approvals`.

**Invoices, payments and ledger** ([Accounting §7](../../plans/archive/data-model-review/Accounting.md#7-the-migration-map))

- `party_acctg_preference` keeps all of Java's fields. No R42 policy row is made, since Java had none of those switches.
  The invoice and order counters are raised to Java's. Set: `java-acctg-preferences`.
- The six posting match tables (`invoice_type_trans_type`, `item_type_gl_account` and the rest) take an ID for each Java
  key (K2). Set: `java-ledger-config`.
- `payment_gateway_config` converts with its Authorize.Net and PayTrace rows. The login moves to a `SystemMessageRemote`
  and is sealed again by the target. Authorize.Net's AIM URL becomes the JSON API of the same environment. Set:
  `java-gateways`.
- `invoice`, `invoice_item` and `invoice_party` keep their IDs and gain an `InvoiceOrganization` book on each side. Nothing
  is reissued or posted. Set: `java-invoices`.
- `payment`, `payment_application`, `payment_gateway_response`, `payment_method_trans` and the settlement postings convert
  with `java-payments`. Each book gets its `PaymentOrganization` and a `PaymentLeg` for each movement. A shared payment
  through a gateway moves once for each successful capture.
- The `acctg_trans` rows of no invoice, payment or application (inventory, shipment, asset, work and manual), their entries
  and reversals convert with `java-ledger`. Its report gives each organization's months.

**Work, requests and people** ([Work §7](../../plans/archive/data-model-review/Work.md#7-the-migration-map),
[Request §7](../../plans/archive/data-model-review/Request.md#7-the-migration-map),
[People §7](../../plans/archive/data-model-review/People.md#7-the-migration-map))

- `work_effort_assoc` takes period IDs, and its recurrence exceptions become `WorkEffortRecurrenceInstance`. Set:
  `java-work-links`. Work parties, products, assets and contacts convert with `java-work-assignments`.
- Asset assignments, pools and meter readings convert with `java-asset-links`.
- Employment salaries, pay grade salaries, position parties, benefits, class parties, leave, pay history with its details,
  class skills and the garnishment wage tables convert with `java-people`.
- Requests and requirements get their organization from `java-owners`. Their notes and attachments are converted below.

**Marketing** ([Marketing-Public §7](../../plans/archive/data-model-review/Marketing-Public.md#7-the-migration-map))

- `java-marketing` converts the following:
  - A campaign's `organizationPartyId` comes from its organization role periods (#48), and the role rows stay as history.
  - `contact_list_party`, `marketing_campaign_party` and `market_segment_party` take period IDs.
  - `tracking_code_visit` takes `trackingCodeVisitId`.
  - `contact_list_email` becomes `ContactListPolicy` periods, split at each template boundary. `unsubscribeConfirmationRequired`
    is Y where a `CONT_UNSUB_VER` row was in effect.

**Content, files and notes** ([Framework-Content §7.1](../../plans/archive/data-model-review/Framework-Content.md#71-legacy-entities-this-read-changes),
[M1](../../plans/archive/Data-Model-Review.md#m1-content-recordcontent-q2), [M2](../../plans/archive/Data-Model-Review.md#m2-notes-are-communication-events-q3))

- `java-files` copies `db_resource` and its files and versions under new IDs. Each file keeps its path, so a
  `dbresource://` location still opens.
- `java-content` converts the eight attachment tables (`invoice_content` through `asset_maintenance_content`) to
  `RecordContent`. Each row gets a new ID, and the old one is kept in the journal. Each file gets an evidence status. In
  `party_content` the typed slots stay, and uploaded files move to `RecordContent`.
- `java-notes` converts the six note tables to `Comment` events, each linked through its record's join:
  `CommunicationEventParty` with `_NA_`, `OrderCommunicationEvent`, `RequestCommEvent`, and `CommunicationEventRecord` for a
  facility or a campaign. `internalNote` becomes `audienceEnumId`. Existing events keep their IDs and get an audience.
  When the audience is uncertain, the event is internal.

**Audit and sequences**

- `java-sequences` raises each target sequence past Java's, since both number from 100000.
- `java-audit` (with `--key-maps`) gives each other `entity_audit_log` row its record's new key, and the old key goes in
  `originalKeyJson`. History that names no record, or several records, gets a `JH` or `JM` ID. An encrypted copy is opened
  with the Java key and sealed again.

**Encrypted fields.** Java's formats (AES-CBC and DES-CBC, with no integrity check) are refused by default: a value in
one reads as `_DECRYPT_FAILED_...`, stays as it is stored, and the server's start logs an error naming what holds some. A
migration turns them on, and off again once nothing needs them:

- *An import* (`import-snapshot` with the source settings' `crypt`) refuses to start until
  `entity-facade@crypt-read-java` is true in the target's runtime. It seals each value in the current format, so the
  production server never needs the setting. `./moq import-rehearsal` sets it for its own targets when the settings give
  `crypt`.
- *Rows copied as they are* from a Java database (a dump of one table, a database moved by hand): set
  `entity-facade@crypt-pass` to Java's `entity_ds_crypt_pass` (or `crypt-pass-old`, where the server has a pass of its own),
  and `moqui_conf__entity_facade__crypt_read_java=true`; for a Java site that changed them, also the salt, iterations and
  algorithm (below); restart; run `org.moqui.impl.EntityServices.rewrap#EncryptedFields`
  (Tools › Service Run, with the `ENCRYPTION_REWRAP` permission) until `oldFormatLeft` is 0; then take the setting out and
  restart. The start warns for as long as it is on.

  The first start that finds every value in the current format marks the database, and no start looks again until an
  import. So after a copy into a database that a server has run on, look at the counts of
  `org.moqui.impl.EntityServices.get#EncryptedFieldStatus`. Values that are plain text, stored before their field was
  encrypted, are named as that: they need `entity-facade@crypt-read-plain` for the rewrap instead.

The key of Java's values comes from the pass, a salt, a number of iterations and the algorithm, and a value opens only
with all four. Only the pass has a property in Java (`entity_ds_crypt_pass`); the others are the attributes `crypt-salt`,
`crypt-iter` and `crypt-algo` of the `entity-facade` element in the site's conf, `20201202`, `10` and
`PBEWithHmacSHA256AndAES_128` unless the site changed them. They have the same names and defaults here, so for a site that
did, set `entity-facade@crypt-salt`, `@crypt-iter` and `@crypt-algo` to its values for the migration. The current format
does not use them. The `decrypt-alt` element for `PBEWithMD5AndDES`, the default of older versions, is in both confs; a
site that changed that one's salt or iterations sets them in this server's too.

Where values are under more than one set (the pass or the algorithm was changed in Java and not every value was written
again), give each other set as a `decrypt-alt` element of its own in the runtime conf, with `crypt-pass`, `crypt-salt`,
`crypt-iter` and `crypt-algo`. An import takes one set, the `crypt` of its source settings.

### What is left behind

No set reads these tables. The Java snapshot keeps them for recovery. An empty table is excluded. A retired table with rows
is reported as `review` and needs a site decision before cutover. It is never dropped without notice
([Retired tables](../../plans/archive/data-model-review/import/README.md#retired-tables)).

| What | Tables | Why |
|---|---|---|
| Unwritten legacy entities ([Unwritten-Legacy](../../plans/archive/data-model-review/Unwritten-Legacy.md), R2, R25) | 55 tables of groups A, B, C and E, among them `billing_account`, `gift_card`, `pay_pal_account`, `bitcoin_wallet`, `gl_reconciliation`, `payment_fraud_evidence`, the `product_class_*` and `product_parameter*` tables, `product_geo`, the `production_estimate*` tables, `party_need`, `uom_group_member`, `entity_sync_remove`, `currency_dimension`, `date_day_dimension` and `work_requirement_fulfillment` | Nothing wrote them, or (group E) nothing read them. `billingAccountId` and `productParameterSetId` keep their values as text. |
| Retired dated associations (K1, R2) | `asset_standard_cost`, `billing_account_party`, `empl_class_responsibility`, `empl_position_responsibility`, `financial_account_party`, `gl_account_party`, `gl_budget_xref`, `market_interest`, `party_carrier_account`, `product_category_party`, `product_work_effort`, `subscription_delivery`, `tax_authority_assoc` | Unwritten, and the clean model has no destination for their rows ([Retired Java tables with dated keys](../../plans/archive/data-model-review/import/README.md#retired-java-tables-with-dated-keys)) |
| `gl_account_type_party_default` | | Retired (B2, R25): Java's posting defaults screen wrote it and no posting read it |
| `product_dimension_type` | | Retired (#43): the target's `UomDimensionType` seed has the twelve types |
| Java's agent tables ([Framework-Comms §7](../../plans/archive/data-model-review/Framework-Comms.md#7-the-migration-map), §12 #52) | the 15 `moqui.a2a` and `moqui.llm` tables except `llm_skill` and `llm_lesson` | Conversations, tasks, messages, artifacts, push configurations and call logs are history of Java's agent, and skill uses go with them. `LlmSkill` rows with no source file and `LlmLesson` rows are content and are to be converted, but no set converts them yet. |
| `artifact_hit`, `artifact_hit_bin` | | OpenTelemetry spans and metrics replace them ([Monitoring](../tools/Monitoring.md)) |
| `service_parameter_semaphore` | | Running state; `NamedLock` replaces it |
| Login keys in use | `user_login_key` | The rows are copied and sign nobody in: a key here names what it opens (`UserLoginKey.scope`), and one with no scope is refused. Each client signs in again for a new key. |
| Fields with no MR place | `UserLoginHistory.passwordUsed`; `AppInstance`'s `databaseHostId`, `initCommand`, `jsonConfig` and `networkMode`; `AppInstanceLink`; the Authorize.Net `certificateAlias`, `apiVersion` and `cp*` fields and PayTrace's `apiVersion`; `ProductStore.yotPoConfigId` | Dropped by the [Framework-Core](../../plans/archive/data-model-review/Framework-Core.md#7-the-migration-map), [Accounting](../../plans/archive/data-model-review/Accounting.md#7-the-migration-map) and [Product](../../plans/archive/data-model-review/Product.md#7-the-migration-map) maps |
| Secrets in the audit log | verification codes | Never copied: the rows have `_VALUE_NOT_IMPORTED_`. An encrypted value longer than Java's 4000 kept characters is `_ENCRYPTED_VALUE_NOT_KEPT_:4000`. |

Inside a set, an `excluded` outcome is final and gives its reason in the journal. Examples: a tracking code typed by hand
is no label (`tracking_by_hand`), the captures of a payment Java voided or declined moved no money
(`captures_of_untaken_payment`), a dimension Java already held is `same-as-uom-dimension`, and the retired internal note
purpose is excluded because its meaning moved to the event's audience. `OrderDecisionReason` leaves the model, but its
reason and description stay on the decision.

### What an operator does by hand

**The source settings.** Keep them in a private file (mode 0600), never on the command line
([The import rehearsal](../tools/Database.md#the-import-rehearsal)).

- `time_zone` and `server_time_zone`: Java's database zone and server zone, as IANA names. Java logs both at its start.
  A wrong zone stops the run before it writes. A key in the hour that spring skips also stops it. Rows in the repeated
  autumn hour are counted ([The source's time zone](../../plans/archive/data-model-review/import/README.md#the-sources-time-zone)).
- `crypt`: Java's pass (`entity_ds_crypt_pass`), and the salt, iterations and algorithm of its values. Without them, the encrypted fields (identifications, gateway logins, audit
  copies) fail as `source-key-missing` or `source-decryption`; so do they with a salt, iterations or algorithm that is not
  what the site's `entity-facade` element has. With them, the target's runtime needs
  `moqui_conf__entity_facade__crypt_read_java=true` for the import ([Encrypted fields](#what-converts)).
- `owner_as_of`, the frozen instant. Keep it on every resume.
- `content_index`, the private index of the copied files. Copies are named by their SHA-256 and stay frozen through every
  restart. Give `originalHash` only where a trusted original digest exists
  ([Record files and evidence](../../plans/archive/data-model-review/import/README.md#record-files-and-evidence)).

**The target and the operator.** Use a disposable runtime with its server off and no other writers. Disable login history
for the run (`moqui_conf__user_facade__login__history_store=false`). The operator needs active `ADMIN` membership and
direct entity permissions:

- create and view on every mapped entity;
- update on `SequenceValueItem` for `java-sequences`, and on `AcctgTrans` for the reversal links;
- create and view on the `DbResource` entities, `RecordContent`, `ProtectedContentUse` and `PartyContent` for the file
  sets.

**The master data.** No import set reads the unchanged tables. Among them are `party`, `person`, `organization`,
`party_role`, `contact_mech`, `product`, `product_category`, `product_store`, `facility`, `user_account`, `enumeration`,
`status_item`, `gl_account`, `payment_method`, `agreement`, `asset`, `time_period`, `tracking_code_order` and
`artifact_group_member`. The inventory reports them as `exclude`, `no set reads it`. The sets' rows name this master
data, so it must be in the target first. Otherwise those rows fail as `target-write-refused`. One way is an entity-facade
XML export of these tables, loaded with `moqui load` or with `./moq import-rehearsal --load FILE`. No reviewed set does
this, so:

- the export must carry the component location rewrite of [Existing databases](#existing-databases);
- on a remote (`SystemMessageRemote`, `EntitySync`, `AuthFlow`, `NetworkPrinter`), `allowPrivateNetwork` starts empty. An
  admin must set it on a remote that points at a private address;
- the credentials of `InstanceImage`, `DatabaseHost` and `InstanceHost` go to a vault item or are entered again, and a
  Java `AppInstance` is carried for reference until it is paired
  ([Framework-Core §7](../../plans/archive/data-model-review/Framework-Core.md#7-the-migration-map)).

Login history and authentication factors are converted only by the `java-proof` mapping, which reads the disposable
rehearsal source. A site's database has no set for them.

**Extensions.** Review a site's own fields and tables before the run. The inventory counts the extension fields on each
table. An extra column on the grant tables could change access, so it stops preflight. The sources do not say how the
other sets treat an extra column. For extensions of the marketing forums and campaign preparations, see
[Marketing-Public §7](../../plans/archive/data-model-review/Marketing-Public.md#7-the-migration-map).

**Payment gateways.** After `java-gateways`:

- check that each remote's usage code (`T` sandbox or `P` production) matches the Java host; another host fails as
  `gateway_endpoint_unknown`;
- for Authorize.Net, enter `publicClientKey`, `validationMode` and the webhook's shared secret;
- for PayTrace, enter `merchantId`, which the v3 API needs and Java never had;
- a gateway of another type keeps the service names Java had (`authorizeServiceName` and the others): before its first
  payment, check that each names a service of this instance that does the same, or set the ones that do.

Before enabling payment methods, resolve the references to excluded wallet and PayPal details.

**Review outcomes.** Resolve every `failed` and `blocked` row, then resume with the same journal and without `--create`
([Resume and reconcile](../tools/Database.md#resume-and-reconcile)). Each reason is listed with its set in
[The Java import sets](../tools/Database.md#the-java-import-sets). The ones that need a decision:

| Set | Reasons | The decision |
|---|---|---|
| `java-prices` | `review-public-price`, `review-price-parties`, `review-price-supplier`, `review-price-organization`, `overlapping-prices` | Correct the source copy and import again with a new journal, or enter the price for the selling organization in the Catalog ([Prices](../../plans/archive/data-model-review/import/README.md#prices)) |
| `java-owners`, `java-approvals`, `java-boms` | `owner_unknown`, `owner_conflict`, `inventory_facility_conflict`, `bom-owner-unknown` | Resolve ownership before enabling readers. Personal tasks and confidential cases get no default organization. |
| `java-contact-consent`, `java-party-contacts` | `review-contact-consent` | Grant a consent only where its purpose and scope are established |
| `java-marketing` | `campaign-owner-ambiguous`, `overlapping-template-bindings`, `conflicting-template-categories` | Resolve before enabling mail. The import never queues a send. |
| `java-notes` | each event's `audienceReviewCode` | Review with the event's links. Unknown audiences stay internal. |
| `java-content` | `missing`, `unverified`, `mismatch` | Verify each file before reuse. Do not infer a past approval from a file first seen at migration. |
| `java-orders`, `java-payments`, `java-ledger` | `order_amount_conflict`, `seller_billing_conflict`, `capture_*`, `ledger_unbalanced`, `ledger_reference_unknown` | Reconcile each book's totals before enabling writers |
| `java-boms` | line failures | The BOM stays incomplete and unreleased until the product's `import#LegacyBom` action or an acknowledgment |
| Dated and configuration sets | `overlaps-installed-period`, `seed-override-differs`, `installed-*-differs`, `dimension-conflict` | Either the seed or hand-loaded row gives way, or the source row does |
| `java-audit` | `JH` and `JM` rows | History of records that are gone or shared. Find them with the query in [The Java import sets](../tools/Database.md#the-java-import-sets). |

**Retired tables with rows.** A site decides what happens to each populated retired table before cutover. Check its
dependent references and any custom exports first. For `work_requirement_fulfillment`, check for source links that do
not match.

**Reconcile.** Compare the rehearsal report with the source: counts with rejects, each organization's posted ledger by
month, invoices and payments by book, grants by group and every table's disposition. Mail stays off until list templates
and consent are resolved. The import never buys a label.

### The cutover

The final write cutoff and the recovery from it ([§9 step 9](../../plans/archive/Data-Model-Review.md#9-next-steps)):

1. **Rehearse** on a copy of production until its report is clean: every `failed` and `blocked` reason decided, the two
   targets alike, the reconciliation explained ([The import rehearsal](../tools/Database.md#the-import-rehearsal)).
   Its elapsed and restart times size the outage window. Its journals stay with its snapshot; the final import's IDs
   match the rehearsal's because they are made from the Java keys ([IDs across imports](#moving-a-moqui-java-database)).
2. **Freeze Java's writes.** Stop every Java writer: its servers, its scheduled service jobs, inbound mail and system
   messages, integrations that write to its database, and the users. Then make the database read-only
   (`ALTER DATABASE ... SET default_transaction_read_only = on`, and end the sessions still open). That instant is the
   write cutoff: it is the snapshot's `owner_as_of`, and no Java write after it reaches MR.
3. **The final import.** Dump the frozen database (its SHA-256 is the snapshot), seed a clean MR target in a dedicated
   dev or test runtime (the importer refuses a production one) and run the sets in order, each with a new journal of
   this snapshot (`--create`) in one private directory, which `java-audit` reads as its `--key-maps`. Each row gets the
   ID the rehearsal gave it: the Java ID, or one made from its Java key. Move the result to the production database:
   both of the target's databases (`moqui save-db` dumps the transactional `moqui` one; the content database,
   `moqui_content`, with PostgreSQL's `pg_dump` and `pg_restore`; on an external server restore both as the role that
   owns the database there, with `pg_restore --no-owner --no-privileges`, since the embedded cluster's roles are not
   there), with the target's seal and keyring, under which the
   import sealed the encrypted fields ([Run-Deploy](../Run-Deploy.md)).
4. **Reconcile** the target with the frozen source as the rehearsal did: the counts and outcomes of every set, history,
   active grants, each organization's posted ledger, invoices and payments open by book, and every source table's
   disposition. A row still held for review is decided now, or written down as accepted.
5. **Enable the writers** in this order: the server with users, then scheduled jobs, then gateways (after their hand-entered
   fields) and mail (after list templates and consent).

**Recovery.** Until MR's writers are enabled, the fallback is to lift Java's read-only setting and start it again:
nothing was written anywhere but the disposable target. Once MR has taken writes, Java is behind it. Before any fallback,
reconcile those writes first: list what MR created or changed after the cutoff (the audit log, and the orders, invoices,
payments, postings and shipments of the period by their dates), and carry each to Java by hand or record it as lost.
Nothing copies MR's writes back to Java. Never run both as writers. Keep the frozen dump, the journals and the report:
the dump is the recovery point of the Java side.

## REST paths of dated links

A dated link has an ID for each of its periods, so a Mantle REST path (`/rest/s1/mantle`) that named one by its old key
(a contact mechanism, or a category and a start) takes that ID. The old key is not accepted in its place: such a call
finds nothing and changes nothing. The list above each path answers the IDs and takes the old fields as parameters
(`?contactMechId=...&contactMechPurposeId=...`, `fromDate` too). The ID must be of the parent in the path.

| Moqui Java's path | MR Moqui's |
|---|---|
| `parties/{partyId}/contactMechs/{contactMechId}` (DELETE), and `postalAddress`, `telecomNumber` and `other` below it (PATCH) | `parties/{partyId}/contactMechs/{partyContactMechId}`, with a GET |
| `parties/{partyId}/contactMechs/other` (PATCH) | `parties/{partyId}/contactMechs/{partyContactMechId}/other` |
| `facilities/{facilityId}/contactMechs/{contactMechId}` (DELETE), and `postalAddress`, `telecomNumber` and `other` below it (PATCH) | `facilities/{facilityId}/contactMechs/{facilityContactMechId}`, with a GET |
| `facilities/{facilityId}/contactMechs/other` (PATCH) | `facilities/{facilityId}/contactMechs/{facilityContactMechId}/other` |
| `products/{productId}/categories/{productCategoryId}/{fromDate}` | `products/{productId}/categories/{productCategoryMemberId}` |

A DELETE ended every current purpose of a party's or facility's contact. It now ends the one period named. A contact
changed by PATCH is a new contact in a new period: the answer has its `partyContactMechId` or `facilityContactMechId`.

New with them:

- `parties/{partyId}/classifications`: GET, POST (starts one and ends the party's other one of its type), and
  `{partyClassificationApplId}` with GET, PATCH (its dates) and DELETE (ends it now).
- `workEfforts/{workEffortId}/parties`: GET and POST beside `replace`, and `{workEffortPartyId}` with PATCH and DELETE.
- `requests/{requestId}/parties`: GET, and `{requestPartyId}` with PATCH (its end and notifications) and DELETE.

A DELETE of a classification, an assignment or a request role that has not begun cancels it at its start.

## Schema files

The framework's XSDs, in `runtime/components/base/framework/xsd/`, are named `mr-<name>.xsd` with no `-3` suffix, so
they are not taken for Moqui Java's schemas of the same vocabulary: `xml-screen-3.xsd` is `mr-xml-screen.xsd`,
`moqui-conf-3.xsd` is `mr-moqui-conf.xsd`, and so on for `xml-form`, `xml-actions`, `common-types`,
`entity-definition`, `entity-eca`, `service-definition`, `service-eca`, `email-eca` and `rest-api` (`git-eca` and
`git-ci` are MR Moqui's own). A file's schema URL is `http://moqui.org/xsd/mr-xml-screen.xsd`, which
`framework-catalog.xml` maps to the local file.

A file that still names `http://moqui.org/xsd/xml-screen-3.xsd` loads and checks the same: `moqui check` and the
loaders pick the schema by the root element, not by the URL. Only an IDE follows the URL. To rewrite a component's
files:

```sh
git grep -lzE '[a-z-]+-3\.xsd' | xargs -0 sed -i -E \
  's#(xml-screen|xml-form|xml-actions|common-types|entity-definition|entity-eca|service-definition|service-eca|email-eca|rest-api|moqui-conf)-3\.xsd#mr-\1.xsd#g'
```

The conf has no `repository-list`: JCR content repositories are not supported. A `repository-list` left in a conf file
is kept as an unknown element and nothing reads it, so delete it.

## Files and the content entities

`DbResource`, `DbResourceFile`, `DbResourceFileHistory` and the git and blob storage entities are in a database of
their own ([Run-Deploy](../Run-Deploy.md#content-database)), so nothing can join them to other entities. A Java
component that finds or writes these rows directly, or has a view-entity or `type="one"` relationship to them, reads
and writes the files through `ec.resource.getLocationReference(location)` instead. The test
`no_service_screen_or_script_uses_the_content_entities` (`cargo test -p moqui-entity content_access`) names any service,
screen or script of the components that still does. Data files may keep their `DbResource` rows: the data loader writes
them to the content database.
