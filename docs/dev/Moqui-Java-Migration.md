# Moqui Java Migration Notes

Notes for moving a Moqui Java deployment, or a component written for it, to MR Moqui. This guide covers names and
locations. The rest is documented elsewhere:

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
for the tables they cover, in the order given there. Keep the original database and the private key map. A full
deployment conversion still needs the remaining mappings (prices, the general audit history of converted entities,
shipments, gateway responses and ledger postings outside settlements) and reconciliation. Stage other source dialects
on PostgreSQL. An MR Moqui database made before 0.1.0 is not upgraded in place: it is cleaned and loaded again.

For `UserGroupMember` and `UserGroupPermission`, the new keys are `userGroupMemberId` and
`userGroupPermissionId`. The `java-grants` set maps each old group, subject and exact start to a period ID.
Use that ID for corrections and removals. Preserve separate scheduled periods and returns after a gap.
Look up each imported audit row by its original key through the journal. A historical subject with no
matching grant retains its own identity without granting access.

Some Java entities changed key or left the model (plans/Data-Model-Review.md, section 11):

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

Records also name the services moved to `mantle.ext.*`: `moqui.service.message.SystemMessageType.consumeServiceName`
(the NACHA return, BAI and OFX message types) and `moqui.service.job.ServiceJob.serviceName` (the NACHA file and
Positive Pay jobs). Reload the data that defines them, or update the names with SQL as for locations above, for
example `regexp_replace(consume_service_name, '^mantle\.account\.(Nacha|PositivePay|Bai|Ofx)Services\.',
'mantle.ext.account.\1Services.')`.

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
