# Orders, tasks and custom fields: where the work stands

For the agent that takes over. The plan, with its decisions (O, T and F numbers) and its table of batches, is
[Order-Task-Screens.md](Order-Task-Screens.md). Written 2026-12-24. This file goes when the work is done.

## In short

**Taken over on 2026-12-24.** Upstream (the first pass of the security proofs) is merged into local master; more sets follow, when the user says so. **Before the full run, stop and wait for the user's word: a set of upstream changes is merged first** (the user, 2026-12-24). In work: release on cancel (its
review's fixes), returns and locks (the last points) and custom fields (its review's fixes). Answers by mail are past 0.1.0.
Agents' briefs start at `briefs/OTC-session2.md`. The heads and states below are those of the handover.

All batches are on local master but four pieces, each on a branch of its own in a checkout under `/mnt/bigdisk/worktrees`. Then come small leftovers
and one full test run. **The user has asked that the full run and the acceptance tests be left to the next agent; acceptance suites, `accept-all`
and raised budgets still need the user's permission. Nothing is pushed by an agent: the user pushes.**

## The four pieces

A branch has the same name in the framework checkout and in the component repositories under its `runtime/components/addon/`.

| Piece | Checkout, branch | Brief and reports (`/mnt/bigdisk/worktrees/briefs/`) | State |
|---|---|---|---|
| A cancelled order releases its card authorizations (O19) | `otc-orders`, `otc/orders-rest` | `OTC-release-*` | merged 2026-12-24 |
| Returns, billing and one order of locks (batch 17) | `otc-payments`, `otc/returns` | `OTC-batch17-notes.md`, `-brief.md`, `-plan.md`, `-step2.md`, `-report1.md`, `-report2.md` | see below |
| Answers to a work item's notice by mail (batch 10, 4 to 6) | `otc-framework`, `otc/commands` | `OTC-batch10-design.md`, `-build.md`, `-fixes2.md`, `-fixes3.md`, `-review2-report.md`, `-review3-report.md` | see below |
| Custom fields on tasks, import, orders, demo fields (batch 11, 6 to 9) | `otc-review`, `otc/custom-fields` | `OTC-batch11-design.md`, `-build.md`, `-report1.md`, `-fixes1.md` | see below |

### State of each, as last reported

**Answers by mail: past 0.1.0** (the user, 2026-12-24), after two more reviews each found a High. The branch `otc/commands` is kept, with its checkout `otc-framework`; its reports are `OTC-batch10-*`, the
probes `probes/rev-mail*`. What was learned and the ways on are in [Future-Plans](Future-Plans.md#answering-a-work-items-notice-by-mail).

**Custom fields: merged 2026-12-24** (tasks, import, orders). Left: the demo fields (commit 9, about 100 lines in mr-boss `data/demo`, section 7 of the design), alone and last, as the specs share
that data.

**Release on cancel: merged 2026-12-24** after three reviews (`OTC-release-*`, probes `briefs/probes/release*`). Beyond O19: money that a gateway took by hand and that is another amount than ours is never
recorded as ours; the payment is charged no more until Accounting records the amount taken (`GatewaySends.js` `takenOther`, `settleTaken`). Left: BOSS cannot settle an amount the gateway does not tell, nor of a
cancelled payment (Marble can); a shared payment with such an amount has no spec; what PayTrace answers after a capture is in Testing-Needed.

**Returns, billing and locks** (`OTC-batch17-review1-report.md`, `OTC-batch17-fixes1.md`): built and reviewed; three High findings in the works (a capture by hand against an invoice, a piece replaced beside one
credited, shares divided under a draft). With the posting guard off, others wait for a card gateway no longer than before. It then merges the release on cancel, takes its locks in the same order, and has a review of
these changes alone.

**Leftovers: merged 2026-12-24** (`OTC-leftovers1-*`): the browser tests, the focus after a save, moves of a task between projects and out of one, a sister company's kits, two broken views. Also a kit
short of a part, which was made and billed at times. What waits until after 0.1.0 is in [Future-Plans](Future-Plans.md#small-points-left-by-the-order-and-task-work).

**Demo custom fields** (`otc-review`, `otc/demo-fields`; `OTC-batch11-demo.md`): in the works.

**Upstream:** the user's follow-up set is merged (1a0b4a18a and its components), so the stop before the full run is over once the last pieces are in.

## Order of what is left

1. For each piece: finish it, merge local master into it, a review by an agent that did not write it, fixes, then land it (below).
   The release on cancel and the locks of batch 17 both take locks on payments: land one, then merge it into the other and run both sets of at-once probes.
2. One run of mr-mantle with the organization filters on (`briefs/filtered-specs/`).
3. One full regression run on a quiet machine (`./moq test-all`; [Build-Test](../docs/Build-Test.md)), then specs over 15 seconds and budgets. The budgets of mr-marble and mr-pass were over in large runs on a loaded machine.
4. With the user's permission: the acceptance specs that this work touched (list in `OTC-end-notes.md`).
5. Remove the merged branches and checkouts `otc-*`. Never touch `sec-*` or `gpl-helper-tags` (it holds uncommitted work), nor `/home/jonesde/work/moquiwork/mr-moqui`.

## How work is landed

- Integrate in `/mnt/bigdisk/worktrees/otc-merge` on `otc/land-next`, made anew from local master in each repository; merge the branch there with `--no-ff`; run the affected specs; then `git merge --ff-only` in the main checkout, each repository. Look at every merge's answer for `CONFLICT` before testing.
- Translations: `briefs/merge-l10n.py` settles conflicts of the sorted files by entry.
- Specs: `<server> test <component...> --db snapshot --workers 2 --spec A,B` (several components: `mr-boss/Name`). A server of local master: `briefs/bin/moqui-master`; after Rust or a framework template changed, build with `/mnt/bigdisk/worktrees/slot cargo build -p moqui` (`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_OPT_LEVEL=1`).
- A change of how orders, invoices or payments behave is also run against `work/Event*`, `marketing` and `product/Shop*`.
- Specs run with authorization off and do not show what the organization filters hide: `briefs/filtered-specs/`. What a person names is found under their filters, what a checked document holds is found past them.
- Reviewers' probes: `briefs/probes/`. Standing rules for lanes: `briefs/OTC.md`, `briefs/OTC-merge-security.md`.

## For the user to do or decide

- Authorize.Net in a sandbox before card entry is used with real customers ([Testing-Needed](Testing-Needed.md)). PayTrace's card fields stay off in production until they have a host name of their own.
- Decisions made for them that they may change: O17, O18, T11, T12, F11. Settled by them on 2026-12-24: an employee's custom fields belong to the employment, not the person (F11), and what is released on a completed order (O19).
- Answered by them on 2026-12-24: authorizations on orders cancelled earlier are released by the daily job after a look-up at the gateway.
