# Data model review: the domain reads

Start with the [current decisions](../Data-Model-Review.md#8-decisions) and
[implementation sequence](../Data-Model-Review.md#9-next-steps). Sections 2–7 give the rules, the R and numbered
decisions in §§10 and 12 refine them. The batch reports in §10 explain earlier proposals. Section 11 records
faults found during the reads, including fixes already made.

Use the files below together for a change that crosses domains. Each gives the evidence, proposed changes and
migration work. The original search counts describe scope at the time of the reads. The revised designs
still need implementation and verification.

Complete the [framework mechanisms](../Data-Model-Review.md#7-framework-support) after baseline capture.
Use fixtures before starting Java mappings or domain changes. Prove the first clean import can resume,
then carry each conversion with its affected readers, writers and reconciliation checks.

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

[Unwritten-Legacy](Unwritten-Legacy.md) records the exceptions as well as the retirements.
[Mechanical](Mechanical.md) lists field candidates for the lint to check again against the surviving definitions.

## Where to follow a change

| Start with | Follow through | Check |
|---|---|---|
| K1, F6 in Framework-Core | Party, Order, Product, People, Request, Work and the other grant owners | A scheduled return, an old reference, a report spanning a gap, a party merge, a delete by id that a security rule must see, and the REST path |
| F5, F10 in [Framework-Content](Framework-Content.md#snapshot-import) | Every domain's migration map and the two inventories | Restart, reconciliation, seed reload and the next generated id |
| D1 in Accounting and Order | Party access, Work billing and Product fulfillment | One application on both books, private fields, seller allocations and reversal |
| M5 in People | Order, Accounting, Work and Request | A rule added while pending, a still-valid vote and a removed approver |
| M1–M3 in Party and Framework-Content | Product, Work, People, Marketing-Public and Framework-Comms | Original bytes and audience after replacement, purge and expiry |
| K5 and M8 in Framework-Core (the one table of locks and counters) | Framework-Content and Framework-Comms | The same entry on the guarded name lists, and one owner for each lock scope |
| M6–M7 in Framework-Core and Party | Accounting, Order, Framework-Content and Marketing-Public | Durable enqueue, partial failure, retries and suppression |

## How to refresh a domain read

1. Check the current decisions and the dependencies in the work order against the domain.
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
   - *Dated associations* (K1). Name the sequenced period id, business match, allowed overlaps, lookup indexes,
     source key and consumers. Keep a natural key only with evidence that a single current state suffices. Check
     as-of readers, scheduled changes, return after a gap, counts, links and the Java rows. Identify writers that
     correct, end or recreate a period and how seed reloads and retries identify it. Name the entity rules, the
     party merge (`DuplicateServices.xml`) and the REST paths that use the old key.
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
   - *Approvals and decisions* (M5, Q4). Map subject, revision, scope, steps, contributors, decisions and extra
     facts. Show how the action rechecks requirements and eligibility, retains valid decisions and prevents
     self-approval.
   - *Operation keys* (M6): each entity with `operationKey` or a like field: its type, whether a unique index covers
     it, and how a retry is made safe in the code (path and line). Flag any that can race.
   - *Queues and deliveries* (M7), *the framework's small mechanisms* (M8) and *the Mantle reuse items* (M9: status
     flow, an organization's view of an enumeration, tags, holds, consent, repeated billing, working hours), where the
     domain has one.
4. **Parallel legacy and new models** (M10). For each area in the domain: what writes each side and what reads it
   (services, screens, jobs, with paths), whether the new side reads the legacy side, and a proposed state for each
   legacy entity. Apply M10 and the disposition inventory. Record unresolved source cases.
5. **Unused entities.** Each of the first pass's candidates in the domain: confirmed unused or not, with what was
   searched. Any other entity of the domain that nothing writes.
6. **Fields.**
   - *The organization* (D1, Q7). Identify the owning party or the reason for an exception. Map shared
     transactions and each organization's private facts, seller grouping, source roles and access checks.
   - *Lists of ids in text* (D2): each, who reads it and how, and the join entity that replaces it.
   - *JSON holding record ids* (D3): each, and whether it becomes rows.
   - *Derived values on an edited row* (D4): each, who writes it and when, and whether it moves to a companion
     entity.
   - *Lifecycle or classification*: each `statusEnumId`, `stateEnumId`, bare `state`, `status`, `stage` or `phase`
     field: is it a lifecycle (then `statusId` to a `StatusItem`) or a classification; and each bare-word class field
     (`kind`, `source`, `mode`, `outcome`): an enumeration or a code the code owns.
7. **The migration map.** Give the full Java key, disposition, MR targets, transformations, references and proof
   of reconciliation. Include rejected and excluded rows. Show how the clean import resumes without duplicating
   work or repeating a business action.
8. **Size of the work.** Distinguish the original counts of matching files from the changed consumers. Recount
   against the merged definitions and include data, access, tests, migration and verification.
9. **Corrections to the first pass.** What it got wrong or missed in this domain.

Left out of a read, because a script lists them for every domain at once in [Mechanical.md](Mechanical.md): the plain
renames of decision Q9 (`createdAt`, `expiresAt`, `*Digest`, the `Flag` suffix), JSON field types, lists of ids in a
short text field, and id fields with no relationship. A read mentions one only where it needs judgment.
