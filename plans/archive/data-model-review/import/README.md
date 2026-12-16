# Clean import rehearsal

This is the limited [Step 3 proof](../../Data-Model-Review.md#9-next-steps). The [inventory](../../../../scripts/data-model/inventory.tsv) gives every
physical table a disposition. The source is a disposable Java PostgreSQL database with synthetic data. The reader
uses one read-only repeatable-read connection. The two independent MR targets run only the seed loader and
the [offline import command](../../../../docs/tools/Database.md). No web server, outbound connector or job runner
participates in the import. Do not point this rehearsal at a live database.

## The whole rehearsal

`./moq import-rehearsal` ([Rehearsal.py](../../../../scripts/data-model/Rehearsal.py); [Database tools, The import
rehearsal](../../../../docs/tools/Database.md#the-import-rehearsal)) runs every set of the registry in order against a
frozen Java database, or with `--empty-schema ../moqui` against the empty schema, into two clean targets, one
interrupted and resumed, compares them, and reports the time, space, restart time, outcomes, reconciliation and
dispositions §9 step 9 asks for. It classifies each table by [dispositions.py](../../../../scripts/data-model/dispositions.py), the rule `java.py
inventory` writes the inventory with. Its acceptance test (`import_evidence::step9_full_rehearsal_on_the_java_schema`)
runs it on the empty schema with the rows of [rehearsal-v1.sql](../../../../crates/moqui-host/tests/fixtures/import/rehearsal-v1.sql) at one row a page, and checks that
every set completes, the three with rows are interrupted and resumed, the targets agree and every table is disposed of.
The scripts refuse a binary that is not this checkout's ([binary.py](../../../../scripts/data-model/binary.py)).

## Assignment restart test

The fixtures below are the evidence of §9 steps 4 to 9 as acceptance tests: `cargo test -p moqui-host --test it
import_evidence:: -- --ignored --nocapture --test-threads=1` (in `./moq accept-all`), one test a step, each running the
fixtures of its step with this script and naming what they show; step 3's is `clean_import_restart`. Run one alone
from the framework root with the local PostgreSQL tools installed and the current Mantle checkout present.
`JavaSchema.py` makes the empty Java schema from the entity definitions of a Java checkout (the tests make it when it
is missing).

```sh
python3 scripts/data-model/JavaSchema.py ../moqui
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui --people
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui --business-roles
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui --marketing
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui --store-policies
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui --prices
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui --audit
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui --owners
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui --invoices
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui --payments
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui --orders
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui --ledger
python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/release/moqui --content
```

The test loads [synthetic work and asset rows](../../../../crates/moqui-host/tests/fixtures/import/assignments-v1.sql) into empty copies of Java
tables. It exercises `java-work-links`, `java-work-assignments` and `java-asset-links`. Each set
stops after its first committed page and resumes with the same journal. A second target reuses
the keys without interruption. The test reloads seeds twice on each target and compares the full
rows in all ten destination tables. The two work link projections report each other's rows as
excluded. The second command uses [People rows](../../../../crates/moqui-host/tests/fixtures/import/people-v1.sql) with the same restart and seed checks.
It checks all eleven tables, including the undated class skill, the pay detail reference and
four installed wage periods at Java decimal precision. The [business role fixture](../../../../crates/moqui-host/tests/fixtures/import/business-roles-v1.sql)
checks a return to a former case assignee and deal representative, simultaneous case roles,
tax registrations, ledger percentages and requirement roles. The [marketing fixture](../../../../crates/moqui-host/tests/fixtures/import/marketing-v1.sql)
checks reentry, two visits in one millisecond, an undated segment member, campaign ownership
and unsubscribe verification even without a template. A failed or blocked row fails the test. Keep the temporary directories private.

### The source's time zone

Java's date and time columns keep no zone. Java writes them in its `database-time-zone`, and its server prints part of
the audit log's keys in its own default zone. The source settings must name both (`time_zone`, `server_time_zone`, IANA
names); Java logs them at its start, as `Database time zone is ...` and `Default locale ..., time zone ...`. A zone Java
does not know becomes GMT there, so give `UTC` for it here; a name the zone database does not have is refused. Each set first
compares audited dates of keys with their columns, and stops before it writes when they differ as a zone would make
them. It prints how many it compared; with none, the settings are all there is to go by.

The command reads every source through the converting reader (`snapshot::Converting`, convert.rs), which for UTC
changes nothing. For a source in another zone it reads the wall time of each column without a zone (PostgreSQL's `timestamp without time zone`,
MySQL's `DATETIME`) in the database's zone and gives the instant, gives a page or lookup key back as the wall time, and
the audit set prints and parses the first two parts of a key in the server's zone. The same zone check runs on it in its
own zones, so a wrong zone in the settings stops the run as a wrong UTC does. The hour an autumn change repeats is one
wall time of two instants: the reader takes the later, standard time one, which is what Java's driver read
(`GregorianCalendar`) and so what every screen, report and posting of Java used, and the run's report counts the rows of
each column that had one (`Converting::repeated`, printed after the outcomes). A journal of a source in another zone is bound to its two zones: a resume with other zones is refused. The source holds nothing that would tell the other, so failing the
row would leave nothing to correct it by. A wall time the spring change skips names no instant, and Java never wrote one
from an instant: outside a key it is read as Java read it (at the offset before the change); in a key it stops the run,
since it would sort beside a real instant. The zone check takes an audited key in the repeated hour as agreeing with its
column when the two print the same.

### Rows already in the target

The dated sets (contacts, facility, catalog, store, work, asset, People, business role, marketing and classification
links) compare each source period with the rows the target holds as well as with each other, since the writer runs with
the entity rules off. A source row over an installed one fails as `overlaps-installed-period` and the rest goes on. The
ids the set makes are left out, so a resume passes over its own rows. Grants and wage tables still take an installed
row that is exactly the source's as the same one, and so do the party contacts: Java and MR both install the payroll
tax authorities'. One with other dates or other text is reported. Review these with the other failures: a seed or a row loaded by hand
has to give way, or the source row does.

### The tables that kept their shape

`--set java-copy`, run right after `java-sequences`, copies every Java table that MR has as the same entity with Java's
primary key and every Java column as a field (§1, "What the port changed"), under its Java keys: 255 tables of parties,
products, accounts, facilities, users, types, statuses, units, geography, documents, forms and the rest, in the order
their foreign keys need, and `--set java-copy-late --key-maps DIR`, run after `java-notes`, the 33 that are detail of
the records the other sets write (a work effort's categories and invoices, an order's or a shipment's messages, a
request's items and their orders, and the financial account transactions, whose entity is create-only and so is
written whole once the payments, invoices and orders it names are: `java-invoices`, `java-owners`, `java-payments` and
`java-ledger` write an invoice item's, a return item's, a payment's and a posting's reference to one empty, and
`java-copy-late` fills it). The
reviewed list is `copy_tables.rs`; `dispositions.py` marks each table `copy` (its `COPY`), and a test checks the two
agree. A field MR added is left empty, `ProductStore.yotPoConfigId` (MR dropped it) and Java's search vectors (`*_tsv`)
are left out, and a column MR has no field for fails its row as `field-not-in-target` when it holds a value. A field
Java encrypted (cards, financial account codes, a mail server's or a remote's secrets, an authentication factor's
option, a person's maiden name) opens with the source settings' `crypt` and is sealed again by the target. A reference
to a row of the same table, or of one copied after it, is filled by a second pass at the end of `java-copy`
(`<table>_links`); one to a record of a later set (an asset's acquiring order, a time entry's invoice) by
`java-copy-late` (`<table>_later`); each fills only an empty field, and only in a row `java-copy` wrote: the later
pass reads `java-copy`'s journal in the `--key-maps` directory, and a row it refused or holds waits for it. A test
checks the list against MR's entity definitions (Mantle's too when its checkout is there): each table's key and a field
for every Java column, and each foreign key naming only rows written before it or filled by a pass.

A row the target installed is taken as that row when every field Java has is the same, else it fails as
`installed-row-differs` for review; so are the records `java-owners` writes (Mantle and Java seed the same holiday
calendar). A reference a pass fills is written empty, never left out, so no field default (a party's `ownerPartyId`
is `_NA_`) stands in its place. A second target that shares the key maps looks its own seed up: a key the map holds
from the first target is no earlier write of this one. MR's seed wins (`installed-seed-kept`, and Java's detail rows of such a parent as
`seed-parent-kept`) for the framework's and Mantle's types, statuses and flows, units, geography, data documents and
feeds, email templates, screen themes, the saved forms and finds of its reports, translations, service jobs and
registered services, payroll tables, user groups and permissions: MR's code and seed were written against them, and Java's row is its own older seed. Where a value a
site may have set itself differs (a group's `ipAllowed` and `requireAuthcFactor`, a job's `paused`, a template's
addresses) the row fails as `installed-row-differs` instead, so a stricter or site-set value is never dropped unseen. A
detail row goes with its parent only where this set's journal says the parent is the seed's (excluded as
`installed-seed-kept`, or taken as the installed row, which `copy_reconciled` records), so a flow, document or job of
the site's own keeps its details; a site's row under a seed type or group (an organization's default accounts, a
facility's location types, a job's users, a menu item of a group) is the site's, compared by its key. An entity sync's
artifact group the target does not have fails as `artifact-group-for-review`, and a card's security code is never
kept (PCI DSS 3.3.2; the remarks count them). Left out on
purpose (each with its reason in the inventory): the security configuration of Java's artifacts (`artifact_group`,
`artifact_group_member`, `artifact_authz`, `artifact_authz_filter`, `entity_filter`, `entity_filter_set`), which a site
reviews by hand; the running state of `artifact_tarpit` and `service_parameter_semaphore`; the instance entities, which
convert with `AppInstance`; and MR's test entities. A table whose MR entity was renamed or split belongs to its set.

An account keeps its password only where MR's login verifies the hash (SHA-256 or SHA-1 of Shiro's `SimpleHash`, or
argon2); another is left out, and so is every reset password, which MR's reset (argon2 alone) never opens: the run's
remarks count them, and those users set one by a reset. Its canonical username is made from its username, and left
empty where two accounts (or one of the target's) have one form, as `UserAccountCanonicalUsername` leaves it. A service
job's lock keeps its last run and no run in flight. `java-logins` then gives each `user_login_history` row an id made
from its Java key, without `passwordUsed`, and `java-events` leaves out a password history row whose hash MR does not
verify (`password-hash-unverifiable`), since a change of password compares the new one with each. A password Java
stored with no type has the type of Java's conf, which the reader names (`SnapshotSource::password_hash_type`: SHA-256,
as Java's default conf has it, unless `Converting::with_password_hash_type` gives the source's), and the type is written
on the row, so MR's own conf is never taken for Java's.

### What the rehearsal's own source leaves for review

Rows of the rehearsal's Java database that fail for a fact of the source, not of the importer: the BOMs of `DEMO_1_1`,
`DEMO_3_1` and `DEMO_PA` (`quantity-unit-missing`: Java's products have no quantity unit, which MR's BOM needs), the
store-wide prices (`review-public-price`) and prices of no internal organization (`review-price-parties`), the two
gateway configurations whose Java login is over an installed test configuration (`installed-config-differs`), an
invoice whose posting and parties disagree on its direction (`invoice_direction_conflict`) and the contacts over an
installed period (`overlaps-installed-period`) or with a solicitation to review (`review-contact-consent`).

An order item that names a price `java-prices` holds for review (R43: the price is reported, not changed, and the
orders that used it are not lost) imports with `productPriceId` empty, and the Java price id is kept in the
`java-orders` journal's `held_reference` table (by target, mapping, source key and field), so the line can name the
price again once it is accepted and imported; the run's remarks count them. A receipt or issuance naming a shipment
item source `java-orders` leaves out (a transfer's or a return's, `not_order_linked`) is treated the same. A reference
to a row a later set writes is written empty and filled by `java-copy-late`: a billing's issuance and receipt
(`java-owners`, after `java-orders`) and a return item's refund payment (`java-payments`, after `java-owners`), as the
financial account transactions above. Only an optional reference is treated so
(`held.rs`, `HELD`): one that is a part of a key, or that says what the row is of (an application's invoice, a
posting's invoice), waits with its row. Rows that fail with what they name: the 2 work
efforts of no internal organization (`owner_unknown`) take their parties along; an invoice of the conflicting direction
takes its items, an application and a posting. A grant of a sealed permission (`GROOVY_SHELL_WEB`) or a membership of a
privileged group the operator may not make fails for review, as the security rules have it. Correct the source or the
target and resume: each waits for the row it names.

### Agent skills and lessons

`--set java-agents` (#52) converts the `llm_skill` rows a person wrote in Java (no `source_location`) to `AgentSkill`
under their ids: Active is published, Proposed a draft, Superseded, Deprecated and Rejected retired; a person's skill is
the site's (`admin`), any other `learned`, so it never lowers a risk; the risk goes to the front matter, the world success
count is the success count, and the summary is the description where Java had none. A skill with a source file is its
component's: one the target has under its name, unowned and with the same body, is taken as that row, one whose body
differs is excluded as `skill-file-in-target`, and one the target lacks as `skill-source-file`. A skill whose name an
unowned target skill has fails as `skill-name-in-target`. Each `llm_lesson` becomes an `AgentLesson` of its title and
body, anchored by its skill's name and, when the skill came over or was taken, its id; a lesson of a skill held for
review waits for it. The other `moqui.a2a` and `moqui.llm` tables are left behind.

### Solicitation as consent

`--set java-contact-consent` writes the consent a Java address's `allowSolicitation` stands for (12 #26: in MR the flag is
derived from `PartyConsent`), run after `java-party-contacts`: an address refused (`N`) under any of its purposes is one
global withdrawal from the import (`PcsImport`) of its marketing purpose, `PcpMarketingEmail` for an email address and
`PcpPhone` for a phone number, dated by its first contact row's last change. A `Y` is held for review
(`review-contact-consent`), never a grant for every organization; an address of another kind has no marketing purpose and
is left out. The [fixture](contact-consent-v1.sql) has an email address refused under two purposes, a refused phone, a
postal address and a granted email; the importer's own test covers a resume.

### Ledger configuration

`--set java-ledger-config` gives each row of the six posting match tables (K2) an id made from its Java key and keeps the
key's columns as fields; run it after the organizations, accounts, tax authorities and enumerations. The target keeps one
row per organization and dimensions, so a row it already holds for them (the DefaultSettings rows both install) is taken
as that row when it names the same accounts, and `installed-mapping-differs` when it does not: correct the target's row
or the source's and resume. The [fixture](ledger-config-v1.sql) has a row of each table, an exact and an either row of one
item type and payment type, and a DefaultSettings row the seed holds as well.

### Accounting preferences and payment gateways

`--set java-acctg-preferences` copies each organization's `party_acctg_preference`; R42 moved MR's own switches to the
dated policies, none of which Java had, so every Java field stays on the preference and no policy row is made. A
preference the target installs for the organization (DefaultSettings, which both seed) is taken as that row when every
field is the same (an empty text is no value), and fails as `installed-preference-differs` when one is not. Java has no
invoice or order counters on the preference (its entity has them commented out; its numbers come from the sequences
`java-sequences` raises), so MR's `invoiceLastNumber`, `orderLastNumber` and `invoiceLastRestartDate` stay empty.

`--set java-gateways`, run before the payments, copies `payment_gateway_config` and, where the source has the
Authorize.Net or PayTrace component, their extension rows (Accounting 6.7 and 7). The login moves to a
`SystemMessageRemote` under an id made from the configuration's (`JAVA_GR_`): Authorize.Net's transaction URL, login and
transaction key, PayTrace's host, username and password, each opened with the source settings' `crypt` and sealed again
by the target as it writes; the configuration names the remote and MR's services of its gateway. The endpoint is MR's
for the environment Java's host names: Authorize.Net's AIM URL (`test.authorize.net` or `secure.authorize.net`,
`.../gateway/transact.dll`) becomes the JSON API `https://apitest.authorize.net/xml/v1/request.api` with usage code `T`
or `https://api.authorize.net/xml/v1/request.api` with `P`, and the webhook's message type and signature of the seed's
`AuthorizeNetSandbox` remote; PayTrace's `api.sandbox.paytrace.com` or `api.paytrace.com` its base URL with `T` or `P`.
Another host fails as `gateway_endpoint_unknown`. The options keep Authorize.Net's duplicate window and PayTrace's
integrator id (opened: no credential in MR); `merchantId`, `publicClientKey`, `validationMode` and the webhook's shared
secret are entered by an operator. A login that does not open fails alone (`source-decryption`, or `source-key-missing`
without the key), and its configuration waits; a configuration of either type with no extension row fails as
`gateway_login_missing`. A configuration the target installs (the test gateways both seed) is the target's own when of
the same type and Java's row holds no login, and its remote and options are left out (`config-installed`); another type,
or a Java login over an installed configuration, fails as `installed-config-differs`, so an operator's credentials are
never dropped unseen.

### Unit conversions and exchange rates

`--set java-rates` copies `uom_conversion` under its Java ids, run after the units. Java kept a factor as a double; MR
keeps a decimal of 12 places (`number-rate`, D5), so the factor is the shortest decimal its double prints, rounded half up
to 12 places, and a factor lost at that precision fails as `invalid-rate`. The framework's units, which both install,
are taken as the installed rows when they convert the same (`installed-rate-differs` when not). The
[fixture](rates-v1.sql) has an installed unit conversion, a rate whose double prints more than 12 places and one lost at
12 places.

### Order decisions and budget reviews

`--set java-approvals` writes Java's `OrderDecision` and `BudgetReview` rows, which no Java service wrote, as approvals
of the one model (M5), run after `java-orders` and `java-owners`. An order's decisions are one approval of the order:
the seller's sales approval (`SapOrder`), or the buyer's purchase approval (`PasOrder`) when only the buyer is an
internal organization, in the state of its latest decision (voided when Java invalidated that approval), with one
imported step and a decision of each row (`AdsImport`, the decider's party, the reasons in words, an invalidation as its
`expireDate`). A budget review is an approval of the budget (`AakBudget`) of the organization of its period, with its one
decision. Neither has a revision, so none holds at an action or waits for anyone. A decision meant for another order
status than approved, rejected or cancelled (`decision-status-unmapped`), a review result other than `BrrApproved`
(`review-result-unmapped`), and an order or budget of no internal organization, or of two sellers (`owner_unknown`,
`owner_conflict`), are held for review with what depends on them. The [fixture](approvals-v1.sql) has an order refused
and then approved, an approval Java invalidated, a decision of an order with two sellers, and an approved budget review.

### Product dimensions and legacy BOMs

`--set java-product-dimensions` writes each Java `ProductDimension` as a `ProductUomDimension` of no market segment
under an id made from its key (§12 #43): its type is the `UomDimensionType` of the same id (the twelve legacy types are
the framework's seed, so `ProductDimensionType` is not imported), the value is copied and its unit is the row's `uomId`.
A row is reconciled with Java's own `product_uom_dimension` rows and the target's for the product and type: the same
value and unit is excluded (`same-as-uom-dimension`), another fails for review (`dimension-conflict`). A row with no
value is excluded (`empty-dimension`); a type the target does not have fails (`dimension-type-unmapped`).

`--set java-boms` (with `--owner-as-of`), run after `java-merchandising`, converts the legacy manufacturing BOM rows
(`ProductAssoc` of type `PatMfgBom`) in effect at the cutoff as `import#LegacyBom` does for one product (M10, #44): a
draft `ProductBom` of the product's owner organization and method `MAIN`, and a draft consume line for each component
whose `legacyAssocKey` is the id `java-merchandising` gives the row, so the product's action later passes over it. The
rows stay as `ProductAssoc` history; a kit's components, other types and rows not in effect are excluded. A product of
no internal owner or quantity unit, or with a `MAIN` BOM of its organization installed, fails all its lines; a line with
a missing, foreign or duplicate component, the product itself, a quantity or scrap factor the BOM refuses, dates that are
not instants (`invalid-bom-row`) or a `ProductAssoc` the target does not hold (`assoc-not-imported`: `java-merchandising`
failed it, and a line's `legacyAssocKey` must name a row) fails alone and leaves its BOM incomplete (`legacyImportComplete` N, the lines in `legacyImportIssuesJson`), so it is not released
before a user runs the product's import or acknowledges them. A sequence of 0 or none is 10, as the action reads it. The [fixture](product-measures-v1.sql) has a converted
dimension, one Java holds already and one in conflict, and a BOM with a clean line, an ended one and a self-reference.

### Prices

Run `--set java-prices` after the parties and their roles, products, stores, agreements and the registered services, and
before the orders, whose lines name prices. A price keeps its ID. The [fixture](../../../../crates/moqui-host/tests/fixtures/import/prices-v1.sql) has a price that follows
another, a quantity tier, one customer's price in a store and a supplier's price.

The price rules (`PricePolicy.js`) run in the importer against the frozen source, since the writer runs without them. A
price they refuse is reported and never changed, so each stays for a person to decide:

- `review-public-price`: no vendor and no customer. Java took such a price for every seller. MR's rules want the
  organization that sells at it. Correct the source copy: set the vendor where one organization sells the product, or
  make a price for each that does, freeze it again and import with a new journal. Or leave it out, and enter the
  price in the Catalog for the organization that needs it. An order line that names the price is held until then.
- `review-price-parties`: a vendor that is not an internal organization with no internal customer, or a customer with no
  vendor. `review-price-supplier`: the vendor of a purchase price has no Supplier role.
- `review-price-organization`: the store, the agreement or its item is another organization's, or is missing.
- `invalid-price-dates`: no start, or an end that is not after it, as a price ended when it began.
- `invalid-price-terms`: a type, purpose, currency, unit, amount or tax that the rules refuse.
- An organization's `allowedPurposeIds` policy is not checked, since Java has none. Review such prices after the import.
- `overlapping-prices` and `overlaps-installed-period`: two prices of one product, type, currency and tier could hold at
  once at the same precedence. Precedence is how many of store, vendor, customer, purpose, quantity unit, term unit,
  agreement and agreement item a price names. One that a price leaves empty matches any.

A rule or price the target installed is taken as the same one when every field is, else it is `installed-row-differs`.

### Transaction ownership

Use `--set java-owners --owner-as-of UNIX_MILLIS` with the instant of the frozen source.
The cutoff is part of the journal revision. Each restart rebuilds temporary indexes from
that source. Active role evidence includes the start and excludes the end. Review
`owner_unknown`, `owner_conflict` and `inventory_facility_conflict` before enabling any
readers. Reconcile unresolved parents and their children together. Preserve personal
tasks, events, unassigned intake and confidential cases without assigning a default
organization. A return between two internal parties has two participants and no sole
owner. Reconcile the dated assignment sets separately. Load referenced parties, external
ids, periods, facilities, stores, assets and other keys before dependent documents.

The [ownership rehearsal](../../../../crates/moqui-host/tests/fixtures/import/owners-v1.sql) uses a bounded vendor assignment and a scheduled
successor, two kinds of returns, a confidential request, a stock movement linked to a count
line and a filing party different from its period owner. Empty mapping tables are checked
for unexpected outcomes. Compare both sets of full rows and reconcile the source keys.

### Invoice books

Use `--set java-invoices` after loading the parties and other referenced master data.
The source stays read-only. Check `invoice` once per original invoice. The journal
projects it again as `invoice_receivable` and `invoice_payable`. Each side either
identifies the book or has the explicit exclusion `no_book`. Reconcile the two
projections separately. Never sum amounts over a join to both sides. Only count
`invoice_item` and `invoice_party` once. A failed header blocks its dependents.

Review unresolved directions, ledger conflicts, overrides and ambiguous status
history. A credit needs posting evidence of its direction. A private state with
no shared issue history falls back to finalized. Neither a missing approver nor
a missing decision time is supplied. The one status history Java kept, approvals and payments too, stays on the shared
invoice (`entity_audit_log` of `Invoice.statusId` by the invoice's ID) and not on either book. Retain the source ledger for the separate
transaction import. The invoice mapper never posts, creates an application or
delivers a document. The [invoice fixture](../../../../crates/moqui-host/tests/fixtures/import/invoices-v1.sql) checks a sent invoice
with buyer approval, a separate supplier bill and a preserved open balance.

### Payment books

Use `--set java-payments` after parties, accounts, methods, files, order references
and invoices. The [payment fixture](../../../../crates/moqui-host/tests/fixtures/import/payments-v1.sql) extends the invoice fixture. Check
one header per payment and one application per source key, including zeroed applications
with their original amounts. Reconcile `payment_out` and `payment_in` separately from
`leg_out` and `leg_in`. The latter use deterministic IDs in the reserved `JAVA_PL_`
namespace. A missing internal participant excludes only its own projection. Resolve
ambiguous overrides, file ownership, posting direction and multi-account reconciliation
before proceeding. A bank statement must match the owner's account and leg.

The set copies `payment_gateway_response` under its Java ids, scoped by its payment's parties as an application is; a
response of a payment the source does not hold fails as `response_payment_unknown`. A payment for the orders of several
sellers that goes through a gateway moves once for each successful capture (`PgoCapture` or `PgoAuthAndCapture` with
`result_success` Y), as `movements` of PaymentOrganizations.js has it: `capture_leg_out` and `capture_leg_in` give each
book's leg of each capture, under an id made from the response's key and the role, with the response and the capture's
amount, and the payment's own legs are excluded as `moves_per_capture`. A payment's captures are checked together before
any moves: all in its currency (`capture_currency_conflict`), each above zero (`capture_amount_invalid`), together no
more than its amount (`capture_exceeds_payment`) and all of it once Java took the payment (`capture_amount_conflict`).
One wrong fails them all and the payment's own leg with the same reason, for review: the payment is never given its
whole amount. Java posted, filed and reconciled the payment once: one capture takes that posting, file and status,
several fail as `capture_posting_ambiguous`, the payment's leg too. The captures of a payment Java voided, cancelled or
declined moved nothing (`captures_of_untaken_payment`), and the payment stays as Java had it. A shared payment with no capture has no leg yet
(`shared_payment_not_captured`); one that Java took with no capture to show fails as `shared_capture_missing`, never
given its whole amount. The [capture fixture](../../../../crates/moqui-host/tests/fixtures/import/captures-v1.sql), over the order fixture (`--orders`), has a payment authorized, captured in two
and declined once.

The settlement projection includes invoice, payment and application ledger rows and
their entries in original currencies. The others are `java-ledger`'s (below). Reversals have reciprocal foreign keys. The
operator needs update permission on `AcctgTrans` for a second pass that links the
previously imported rows only after checking their other values and both references.
Source stamps are preserved even when unknown. Reconcile both directions in
`acctg_trans_links`, exclude rows with no reversals and resolve any missing counterpart. A transaction's links wait for
it and for the other one; a reversal of a transaction of the other ledger set (a settlement's reversed by a manual
entry) fails in both as `reversal_outside_set`, never waits.
Check the two invoice books against the original and base amounts. The rehearsal
expects USD 60 outstanding in the seller's books and EUR 54 in the buyer's books
at the historical 0.9 rate. A restart must yield the same rows without reposting.

### Ledger postings outside settlements

`--set java-ledger`, run after `java-owners`, `java-shipments` and `java-payments`, copies the `acctg_trans` rows that
name no invoice, payment or application (inventory, shipment, asset, work and manual postings) under their Java ids,
with their entries, the reversals between them (a second pass, `acctg_trans_links`, as in `java-payments`) and the bank
statement lines matched to them, which `java-payments` excludes as `outside_settlement`. Each keeps its organization,
amounts, currencies and dates. A posted transaction whose debits are not its credits fails as `ledger_unbalanced`, and an
unposted one is imported as the draft it is; one of no internal organization fails as `ledger_organization_unknown`, and
a row naming a record that is not there as `ledger_reference_unknown` or `ledger_account_unknown`: an issuance, receipt,
count, shipment or work effort, which a set imports, by the source; an account, asset, party, journal or product,
which `java-copy` imports, by the target (a financial account transaction is written by `java-copy-late`, which fills
the reference). A failed transaction's entries and links wait with it. The
run's report reconciles the ledger: each organization's months (in the source's database zone), with
the source's transactions, debits and credits, and the count of unbalanced ones; compare the target's sums of the same
months. The [ledger fixture](../../../../crates/moqui-host/tests/fixtures/import/ledger-v1.sql) (`--ledger`) has an issuance posting and its reversal, a draft that does not
balance and a bank fee with its statement line; the importer's own tests have the transactions that fail.

### Shipments and labels

`--set java-shipments`, run before `java-orders` (whose shipment lines name the shipments' items), copies the shipments,
their items, contacts, parties, route segments, packages, package contents and package route segments under their Java
keys. A shipment's work efforts come after `java-owners`, with `--set java-shipment-work`, which fills them into the
rows already written. Each label a package's route segment holds, outgoing or return, is also one issuance in
`ShipmentPackageLabel` (Java kept one of each a segment), with the segment's carrier, method and gateway, its tracking,
gateway ids, file location and date, what the carrier charged in the segment's or shipment's cost currency, and
`SplRefunded` where the gateway's refund status says it was refunded (`SUCCESS`; a refund pending or refused leaves the
label issued, and the run counts those); a tracking code with nothing of a label was typed by hand and is no
issuance (`tracking_by_hand`). The label's image stays on the segment: the import keeps no label file of its own
(`recordContentId` empty) and never buys a label. The segment and its labels get the one organization of the shipment's
lines that `java-orders` writes, else of its dispatching and receiving organizations, and none where there are two. The
[shipment fixture](../../../../crates/moqui-host/tests/fixtures/import/shipments-v1.sql), over the order fixture (`--orders`, which runs `java-shipments` first), has a
refunded label, a return tracked by hand and a transfer's return label.

### Seller orders

The [order fixture](../../../../crates/moqui-host/tests/fixtures/import/orders-v1.sql) runs `java-shipments`, `java-orders` and `java-payments`, with the
[shipment](../../../../crates/moqui-host/tests/fixtures/import/shipments-v1.sql) and [capture](../../../../crates/moqui-host/tests/fixtures/import/captures-v1.sql) fixtures appended. Seller B
keeps the original order number and the shared authorization. Seller A receives its own
order and the payment for its part. A USD 10 discount reduces the two sellers' totals
to USD 36 and USD 54 respectively. The shipment keeps both item sources. The test checks
the keys, exclusions and destination rows after restart and on a separate clean import.

For a populated source, run all three of `java-orders`, `java-owners` and `java-payments`
against the same frozen snapshot. Rebuild the owner and payment journals for the seller
mapping revision. Reconcile missing counterpart rows before enabling writers. The order
set covers order-linked shipment lines. It reports transfer-only and return-only sources
as `not_order_linked`, outside this projection. The sets leave ambiguous ownership,
part or billing evidence for review. Multiple sellers need one customer and currency,
and the collecting party must own an order. Without a shared payment the first part
determines the lead. Unassigned charges use the eligible product value by seller, with
ties in remainder order starting at the lead. A seller receiving an application
through another seller gains a receivable book without a second movement.

A declined, void or cancelled payment does not say who collected, and neither does a refund that
failed. A payment refunded in full (by refund payments, or with Java's retired `PmntRefunded`) counts
only when the order has no live payment. The sellers' totals are Java's: each line is quantity by
selected amount by unit amount to 2 digits, a half away from zero, and each part is the sum of its lines
to the digits of the currency: those its `uom` row gives, else the ISO currency's, since Java's own
data gives none. Java's cancel already takes its quantity off the line, and an amount
already included in the price stays in it. The sum must equal Java's grand total, or the order is held
as `order_amount_conflict`.

### Record files and evidence

The [content fixture](../../../../crates/moqui-host/tests/fixtures/import/content-v1.sql) uses the same source ID on four tables. It keeps the party's logo and
photo in their typed slots and maps the other files by source table and full key.

Run `java-files` first. It copies the files Java kept in its own database (`db_resource`, `db_resource_file` and
`db_resource_file_history`): the tree, each file's bytes and its versions, with their dates and users. Every file
keeps its path, so a `dbresource://` location in an imported record opens. The rows get new IDs, since both
databases number theirs alike, and a file over the size the target keeps in a row becomes a content blob. A
directory the target has at the same path is the same directory. A file it has there is kept: `java-files`
takes it as the same one when the bytes are equal and reports `installed-file-differs` when they are not. The
operator needs create and view access to the three entities.

`java-content` reads the eight Java attachment tables and `party_content`. Load the referenced
records and users first. The import operator needs create and view access to `RecordContent`,
`ProtectedContentUse` and `PartyContent`, and to the `DbResource` entities for a supplied slot file.
Review rows with unknown party types or specialized metadata before proceeding.

Run `import-snapshot --set java-content` with the usual snapshot arguments, `--owner-as-of` as for
`java-owners`, and optionally `--content-index /private/frozen/files.json`. A file's organization comes from its
record in the frozen source, by the rule the application uses, with a request's roles as of that instant. Keep
the index private (mode 0600), in the same
directory as copies of the observed files, named by the SHA-256 of their raw bytes. A copy must be a regular
file: a link is refused. Keep that directory frozen through every restart. The index digest is bound to the
journal. For example, this entry records the bytes of a file whose original digest was unavailable.

```json
{
  "snapshot": "same-id-as-the-frozen-source",
  "entries": [{
    "table": "invoice_content",
    "id": "100001",
    "location": "dbresource://proof/document",
    "observedAt": "2026-01-02T00:00:00Z",
    "sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
  }]
}
```

Use the source table and first primary key value. For `asset_maintenance_content` include
`contentDate` with the exact original instant. `location` must match the source. The importer
never fetches that URL. An entry that names no source row stops the run before it writes, with the
entry's table and key. Where an independently trusted original SHA-256 exists, include
`originalHash`. Never copy a new observation into that field. An absent file has no `sha256`.
A file that Java kept in its database needs no entry: `java-files` brought its bytes, and the attachment is
`unverified` as of the instant given. Any other attachment without an entry is imported as missing. With bytes present the importer
checks the supplied observation, streams the copy into the content store and retains one
use per row. A matching original hash verifies it. A different original is a mismatch.
A new observation alone stays unverified. Reconcile every status before enabling reuse.
Keep the original files and journal when resolving unverifiable records.

A typed party slot (a logo, a photo, an identity document) is read by its location and has no evidence status. A
supplied file is put where the application keeps one, under the party and the slot, and the slot points there
(`slot_key_invalid` when their IDs cannot be a path). Bytes that do not match the original's digest are not put there
(`slot_file_mismatch`), and a different file at that path is not replaced (`slot_file_differs`). A slot with no
supplied file keeps its old location.

The map for `invoice_content` supplies the new key for dependent receipt references. Java's
base schema has no MR expense extension. When importing an extension, resolve the old receipt
against that mapping, check both invoice IDs and bind its own use to the reviewed bytes.
Do not infer historical approval from a file observed only at migration time.

### Audit history

Run `--set java-audit` after every other set is whole in the target, with `--key-maps` naming the directory that
holds their journals; its own can be there too. A row whose record's set has no journal there, or is not whole in this
target, is blocked and names the set. Run that set, then this one again without `--create`. A row of a record that
another set holds for review waits for it the same way, and so does one whose record is in the source and not yet in the
target. Run `java-sequences` before anything else writes in the target: both systems number from 100000, so a new
record could get the ID of one Java deleted. `java-audit` refuses a target whose sequences are behind. [Database tools](../../../../docs/tools/Database.md) says how each
row is translated and how to find the history that no imported record matches.

The [fixture](../../../../crates/moqui-host/tests/fixtures/import/audit-v1.sql) runs over the order fixture: a contact's and a meter's history under their new
keys, a deleted contact's and product's, a part that went to the other seller, a charge both sellers have, a verification code, and
a product whose key did not change.

### Reconciling list templates

`java-marketing` reads Java's `contact_list_email` twice, once for starts and once for ends.
A period begins at each change where a template binding remains active. When several
bindings change together, one owns the new ID. The remaining boundary projections are
excluded. A gap produces no period. Check `contact_policy_source` in the journal for the
complete mapping, including a binding that spans several policies. Join each contribution's
`mapping` and `owner` to `etl_key_map.mapping` and `etl_key_map.source_key`, and verify
the corresponding `outcome` is written on the intended target. Count distinct original
keys separately from destination periods. The fixture has three keys, five policies and
seven contributions. Resolve conflicting active categories, overlapping bindings of the
same type and unsupported template types before enabling mail.


## Retired Java tables with dated keys

The [source inventory](../../../../scripts/data-model/inventory.tsv) records the former keys and counts. Run the inventory on the
frozen source. For the following tables an empty table is excluded. A populated table needs a site
decision before cutover. Preserve the source and its dependencies until every affected row is accounted
for. The clean model has no destination for these rows.

- Product and shipment tables include `product_work_effort`, `asset_standard_cost`, `party_carrier_account`,
  `product_category_party`, `market_interest` and `subscription_delivery`. The product category master
  no longer exports a parties detail. Check custom category exports and contact deletion rules.
- Finance tables include `gl_budget_xref`, `gl_account_party`, `billing_account_party`,
  `financial_account_party` and `tax_authority_assoc`. Check custom financial account parties links.
  The tax authority association types are no longer seeded.
- The position tables `empl_position_responsibility` and `empl_class_responsibility` leave with their
  responsibility enumerations. Check local extensions that reference these codes.

## Reproduce

Run from the MR root, on Linux with Docker, PostgreSQL 18's image, Python 3, Java 21 and a release build with
the embedded database and dev tools. Use the sibling Java checkout and component revisions in the
[baseline](../baseline/revisions.txt), with its built `moqui.war` and PostgreSQL JDBC driver in the runtime.
The Java source inventory reads the [original model export](../baseline/model/README.md) in
`target/data-model/model/original/java.json`. Set `--out target/data-model/model/original` on the first export.
The rehearsal creates a new private directory at `target/data-model/java`. Keep an earlier source in a separate
directory before running `init` again.

```sh
src=scripts/data-model/java.py
python3 "$src" init
python3 "$src" seed
python3 "$src" fixtures
python3 "$src" freeze
python3 "$src" inventory
diff -u scripts/data-model/inventory.tsv target/data-model/java/inventory.tsv

export MOQUI_IMPORT_REHEARSAL_BINARY="$PWD/target/release/moqui"
cargo test -p moqui-host --test it clean_import_restart -- --ignored --nocapture
python3 "$src" stop
```

The seed step loads seed, seed-initial and install data, then the Example component's shipped
`ExampleZzzDemoData.xml`. The fixtures step loads seven rows through Java. The freeze step generates 200,016
additional history rows and two historical audit subjects in PostgreSQL. On a new capture the framework's
own telemetry counts (`artifact_hit` and `artifact_hit_bin`) can differ. Check the inventory diff and require
matching source keys, dispositions and counts in the five tables being mapped.

The Java commands copy component and runtime inputs into a new directory before loading anything. The source
container listens on loopback only. Keep it running from `freeze` through the test. The SHA-256 of its private
custom-format dump identifies that run. Different initializations generate new encryption keys, timestamps and
dump identities. The scripts record the connection, encryption settings and test operator only in private files.
Do not commit the settings, logs, dump, work databases or SQLite journal. The test starts fresh target directories
under `target/data-model/restart-*` and saves aggregate checks in `result.json`. A failure keeps the journal and logs
for inspection. The source has no external content in the five mapped projections. No application extensions
contribute fields to these projections. The test entity with no SQL backing is absent from PostgreSQL.

## Mapping version java-proof-1

| Java table | In scope | Outside scope | Key and consumer |
|---|---:|---:|---|
| user_group_member | 2 | 2 | Map the two ProofExternal periods by group, account and exact start. Exclude the two Example demo accounts. Keep the gap and scheduled return. Audit history resolves a period by the entire former key. |
| user_group_permission | 2 | 26 | One new grant and one matching ADMIN_PASSWORD seed override. Compare the installed identity, business fields and both endpoints. Conflicting ends fail. The installed seed retains its own stamp. |
| entity_audit_log | 2 | 12 | Preserve both source audit IDs, original positional keys, business identities and stamps. A deleted subject has a distinct historical ID and no live grant. |
| user_authc_factor | 1 | 1 | Decrypt the Java value, change the factor ID, seal on insert and reread with the new ID. The account is an external identity. |
| user_login_history | 200017 | 0 | Map account and start to a reserved sequence ID. Preserve outcomes, end dates and last update stamps, including an explicit unknown. The reader has no access to password_used. There are no visit references in these rows. |

The matched seed counts as a reconciled identity. The other 41 rows in these five tables are explicitly excluded.
The other 569 tables are outside this conversion. A target seed provides the referenced group, installed permissions
and factor type. Secured application data, other domains and content migration need their own reviewed projections.
Each grant kind has a nonnumeric namespace for installed IDs. The rehearsal reserves through 900010 for the two
period sequences and 2000000 for login history on each target. Normal sequence allocation must advance past them.

The first target deliberately lacks ProofGroup. Its two membership writes and one permission write fail, so the
dependent audit record waits. A different audit record, the encrypted row and the login history proceed. The
test interrupts after the first 2048 login rows commit, before that cursor advances. It resumes, counts outcomes,
supplies the missing group, and retries earlier errors before dependent rows. The second target shares the map
and has its own outcome rows and checkpoints. It runs without interruption. Both targets must match the source
projections and each other, including after two seed reloads. Catalog checks cover the primary keys, group
foreign keys, validated constraints and removal of the password column. The command checks the model against
the live catalog before writing.

## Review the results

Use the [verification record](verification.md) for the reconciled counts and performance comparison.
After the grant changes, run `python3 plans/archive/data-model-review/import/measure.py` from the repository root
with all application components installed. The script reuses the [baseline workload runner](../baseline/workloads/README.md)
and supplies an ID for each synthetic membership. A row count or result hash difference stops the comparison.

### Record references

Use [record-references.tsv](record-references.tsv) to find paired columns during a type or key migration. Match the
full type name, then resolve the key through the source map. Apply each pair together, including both sources of
a production cost. For a split record resolve the owner from the domain link first and report ambiguous rows for
review. Keep the adjacent revision, line and part fields. Also rename the type keys in RecordLinkType,
ConfidentialRecordType and ResourceDriveRecordFolder. A disabled reference-only type confers no read access.

### Notes and event audience

With jobs, readers and writers stopped, run the existing Mantle [audience backfill](../../../../crates/moqui-host/tests/fixtures/import/audience-backfill.sql)
in a transaction against the **pre-M2** PostgreSQL schema. Preserve the original work update flags and
purpose links until the results are reconciled. Review every listed event and its links, especially shared
case/project messages. Confirm zero empty audiences on events and updates before switching readers.
Reapplying the script preserves explicit values. The offline conversion checks current project roles and
contact relationships at cutover. The frozen Java importer uses the event timestamp and flags missing proof. Client membership, participant and record access still
apply to external events.

For a frozen Java source use `--set java-notes` after loading accounts, parties, requests, work, orders,
facilities and campaigns. The mapper preserves original event IDs. The six dated note tables get deterministic
event IDs and separate subject mappings. It rejects ambiguous seller references. The retired internal purpose
has an excluded outcome because its meaning moved to the event. Review `audienceReviewCode` with each
event's links. Unknown audiences stay internal. Do not promote a whole thread on one participant's evidence.
Run `python3 crates/moqui-host/tests/fixtures/import/AssignmentRestart.py target/debug/moqui --notes` for a
disposable rehearsal including the existing database backfill, interruption, resumption and seed reloads.

### Retired tables

The legacy entities nothing writes leave the MR model ([Unwritten-Legacy](../Unwritten-Legacy.md), R2, R25): 55 tables
of groups A, B, C and E, from `agreement_addendum` to `work_requirement_fulfillment`, with the earlier K1 retirements.
No set reads them. The [inventory](../../../../scripts/data-model/inventory.tsv) gives each its source count and its reason (`R2 retired,
Unwritten-Legacy A`, and so on); `java.py inventory` marks a table with rows `review`, never an empty exclusion, and
those rows wait for a decision before cutover. The Java snapshot keeps them for recovery. `java-owners` no longer reads
`return_contact_mech`, `return_system_message` or `budget_scenario_application`.
