# Data model review: the domain reads

The second stage of [Data-Model-Review](../Data-Model-Review.md). The first pass read every entity's name, key, field
list and description and made proposals; its section 8 has what the user decided. A domain read takes one domain and
checks each proposal and decision against the code: the entity definitions in full, the services and scripts that
write and read them, the screens, the data files and the tests. Its result is one file here, named for the domain,
holding the exact changes for that domain and what the migration from Moqui Java needs for each.

Nothing in the model is changed by a read. A read writes its own file and nothing else.

| Domain | Packages | File |
|---|---|---|
| Party and communication | `mantle.party` and below | [Party.md](Party.md) |
| Accounting and ledger | `mantle.account.*`, `mantle.ledger.*`, `mantle.other.*` | [Accounting.md](Accounting.md) |
| Order, sales, shipment, facility | `mantle.order.*`, `mantle.sales.*`, `mantle.shipment.*`, `mantle.facility` | [Order.md](Order.md) |
| Product and inventory | `mantle.product.*` | [Product.md](Product.md) |
| Work, production, maintenance | `mantle.work.*` | [Work.md](Work.md) |
| Request and support | `mantle.request.*` | [Request.md](Request.md) |
| People | `mantle.humanres.*` | [People.md](People.md) |
| Marketing, forum, public, Smithy, EDI | `mantle.marketing.*`, `mantle.forum`, `mantle.public`, `mantle.smithy`, `mantle.edi`, `ironstone.*` | [Marketing-Public.md](Marketing-Public.md) |
| Framework: security and server | `moqui.security.*`, `moqui.server.*`, `moqui.service.*`, `moqui.basic` (not email), `moqui.entity.*`, `moqui.edge`, `moqui.monitor` | [Framework-Core.md](Framework-Core.md) |
| Framework: resource, screen, mail, tools | `moqui.resource.*`, `moqui.screen.*`, `moqui.basic.email`, `moqui.report`, `moqui.database`, `moqui.etl`, `moqui.dev*`, `moqui.terminal`, `moqui.calc` | [Framework-Content.md](Framework-Content.md) |
| Framework: chat, calls, agents, maps | `moqui.chat`, `moqui.call`, `moqui.xmpp`, `moqui.agent*`, `moqui.llm`, `moqui.maps` | [Framework-Comms.md](Framework-Comms.md) |

Gathered from the reads: [Unwritten-Legacy.md](Unwritten-Legacy.md), the legacy entities nothing writes (decision
R2); [Mechanical.md](Mechanical.md), the renames and type changes that need no judgment.

## What a read does

1. Read [Data-Model-Review](../Data-Model-Review.md) whole: section 2 (the rule), sections 3 to 6 (the proposals) and
   section 8 (the decisions, which govern).
2. Read the domain's entity definitions in full, with their extensions and views: under
   `runtime/components/addon/mr-mantle/entity/<domain>/` for Mantle, `runtime/components/base/framework/entity/` for
   the framework. The Moqui Java definitions are in the Java checkout beside this one (`../moqui`): the framework's
   `framework/entity` and its mantle-udm component's `entity` directory, for what an entity was before the port.
3. For each proposal that touches the domain, find what the code does: the services and scripts
   (`runtime/components/addon/*/service`, `script`, and for the framework `runtime/components/base/*/service` and the
   Rust in `crates/`), the screens (`runtime/components/addon/mr-marble`, `mr-boss`, `mr-pass`, and
   `runtime/components/base/*/screen`), the data files and the tests. Confirm a proposal, change it, or drop it, with
   the evidence.
4. Write the file in the form below.

Evidence is a path and a line (`service/mantle/party/ContactServices.xml:212`), not a name match. Where something
was not checked, the file says "not checked", never a guess. A finding the first pass got wrong goes in the last
section; that is as useful as a confirmation.

## The form of a domain file

Tables where the content is a list. No preamble, no restating of the plan. Aim for under 700 lines.

1. **Summary.** Ten lines at most: what is confirmed, what is dropped, the largest items of work.
2. **Keys.**
   - *Dated associations* (decision Q1). For each entity of the domain with a date in its key that is an association
     of ids: the key now, the natural key without the date, and whether it is an exception that needs a sequenced id.
     The test of an exception: does any service, screen, data file or test make or rely on two rows for one natural
     key (two separate periods)? Name them. Then the services that create a second row where they will have to update
     (expire and create again), each with its path and line.
   - *Dated settings rows and events keyed by their time*: the sequenced id's name for each, and what refers to the
     row by its date today.
   - *A match dimension or a type in the key* (K2): for each, whether one row per value is a rule of the business, and
     the proposed key.
   - *Key names shared with an unrelated entity* (K3): the new name.
   - *Extensions* (K5): fields of a general entity that belong in an extension keyed by its key, with the fields
     listed and the extension named; who reads and writes them.
3. **Merges.** Only those that touch the domain.
   - *Content* (M1, Q2): each `*Content` entity: merges into `RecordContent` or stays, and what refers to it by
     relationship, view entity or foreign key.
   - *Notes* (M2, Q3): each note entity: who writes and reads it, and what the conversion to a communication event on
     a record has to carry (internal flag, user, date).
   - *References to any record* (M3): each (entity name, id) pair of fields, its spelling now, and what it can point
     at.
   - *Policies and settings* (M4): each, with its key now and what differs from the one form.
   - *Approvals and decisions* (M5, Q4): each approval or decision entity and each set of approval columns on a
     document: its fields mapped to subject, revision, policy, step, outcome, who, when, why; the facts that have no
     place in that and would go in an extension; and how self-approval is prevented today.
   - *Operation keys* (M6): each entity with `operationKey` or a like field: its type, whether a unique index covers
     it, and how a retry is made safe in the code (path and line). Flag any that can race.
   - *Queues and deliveries* (M7), *the framework's small mechanisms* (M8) and *the Mantle reuse items* (M9: status
     flow, an organization's view of an enumeration, tags, holds, consent, repeated billing, working hours), where the
     domain has one.
4. **Parallel legacy and new models** (M10). For each area in the domain: what writes each side and what reads it
   (services, screens, jobs, with paths), whether the new side reads the legacy side, and a proposed state for each
   legacy entity: still the record, history only, or converted by the ETL and commented out. The user decides.
5. **Unused entities.** Each of the first pass's candidates in the domain: confirmed unused or not, with what was
   searched. Any other entity of the domain that nothing writes.
6. **Fields.**
   - *The organization* (D1, Q7): each transactional header of the domain that has no `organizationPartyId`, and how
     the organization is found for an existing row (which role or party field).
   - *Lists of ids in text* (D2): each, who reads it and how, and the join entity that replaces it.
   - *JSON holding record ids* (D3): each, and whether it becomes rows.
   - *Derived values on an edited row* (D4): each, who writes it and when, and whether it moves to a companion
     entity.
   - *Lifecycle or classification*: each `statusEnumId`, `stateEnumId`, bare `state`, `status`, `stage` or `phase`
     field: is it a lifecycle (then `statusId` to a `StatusItem`) or a classification; and each bare-word class field
     (`kind`, `source`, `mode`, `outcome`): an enumeration or a code the code owns.
7. **The migration map.** One row for each legacy entity this read changes: the Java entity and key, the MR entity
   and key, and how a row maps (a field copied, a value derived, rows collapsed, rows converted to another entity).
8. **Size of the work.** For the changes above: entities changed, and the number of service, script, screen, data and
   test files that name them.
9. **Corrections to the first pass.** What it got wrong or missed in this domain.

Left out of a read, because a script lists them for every domain at once in [Mechanical.md](Mechanical.md): the plain
renames of decision Q9 (`createdAt`, `expiresAt`, `*Digest`, the `Flag` suffix), JSON field types, lists of ids in a
short text field, and id fields with no relationship. A read mentions one only where it needs judgment.
