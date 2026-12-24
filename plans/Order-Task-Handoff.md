# Orders, tasks and custom fields: where the work stands

For the agent that takes over. The plan, with its decisions (O, T and F numbers) and its table of batches, is
[Order-Task-Screens.md](Order-Task-Screens.md). Written 2026-12-24. This file goes when the work is done.

## In short

**Taken over on 2026-12-24.** Upstream (the first pass of the security proofs) is merged into local master; more sets follow, when the user says so. In work: release on cancel (its
review's fixes), returns and locks (the last points), custom fields (checks before its review), and the fourth review of the mail answers, which land last and are in 0.1.0 (the user).
Agents' briefs start at `briefs/OTC-session2.md`. The heads and states below are those of the handover.

All batches are on local master but four pieces, each on a branch of its own in a checkout under `/mnt/bigdisk/worktrees`. Then come small leftovers
and one full test run. **The user has asked that the full run and the acceptance tests be left to the next agent; acceptance suites, `accept-all`
and raised budgets still need the user's permission. Nothing is pushed by an agent: the user pushes.**

## The four pieces

A branch has the same name in the framework checkout and in the component repositories under its `runtime/components/addon/`.

| Piece | Checkout, branch | Brief and reports (`/mnt/bigdisk/worktrees/briefs/`) | State |
|---|---|---|---|
| A cancelled order releases its card authorizations (O19) | `otc-orders`, `otc/orders-rest`; a copy with master for review in `otc-quantity`, `otc/release-review` | `OTC-release-on-cancel.md`, `-report.md`, `OTC-release-review.md` | built, reviewed, fixes to make; see below |
| Returns, billing and one order of locks (batch 17) | `otc-payments`, `otc/returns` | `OTC-batch17-notes.md`, `-brief.md`, `-plan.md`, `-step2.md`, `-report1.md`, `-report2.md` | see below |
| Answers to a work item's notice by mail (batch 10, 4 to 6) | `otc-framework`, `otc/commands` | `OTC-batch10-design.md`, `-build.md`, `-fixes2.md`, `-fixes3.md`, `-review2-report.md`, `-review3-report.md` | see below |
| Custom fields on tasks, import, orders, demo fields (batch 11, 6 to 9) | `otc-review`, `otc/custom-fields` | `OTC-batch11-design.md`, `-build.md`, `-report1.md`, `-fixes1.md` | see below |

### State of each, as last reported

**Answers by mail** (`OTC-batch10-fixes3-report.md`): built, trees clean, nothing half done. Heads: framework 59e6e10c3, mr-mantle d7597d4e4, mr-boss
8f29818c, mr-l10n 25410ae. Private notes get no reply address and no mail is ever deleted: two rounds of rules for private answers each had
a hole. Next: run `WorkItemMail,ProjectRequests,CommsHome,MailSettings,CustomerServiceChannels` (not rerun after the last small changes), a review
with the probes in `briefs/probes/rev-mail/` (`own4.js`, `own5.js`), land. It can wait past 0.1.0 without harm: an organization with no reply account has none of it.

**Custom fields** (`OTC-batch11-report2.md`): tasks (6), import (7) and orders (8) built and committed, not reviewed; demo fields (9) not started. Trees clean. Heads:
framework f87abf918, mr-mantle f617c3a49, mr-boss 54f9ca2fb, mr-l10n e4eb19a. It changes Rust: build its own server. Next: merge local master, rerun `cargo lint`,
`cargo lint-min`, the screen lint and the HEMP check (not run after the last change), a review (the report's end says where to look hardest: `WorkItemCustom.js`,
`Edit.xml toldValues`, `WorkItemFind.js`), land; then commit 9 alone and last, as the specs share its data (what it holds is in the report and in the design's
section 7). Open: bulk Edit was not seen in a browser; order pages count 2 to 4 queries more with no field defined, part of it noise; three specs are over their time on a loaded machine; agents' tools were not tried.

**Release on cancel** (`OTC-release-review-report.md`): built, reviewed once, **not ready to land**, no fixes begun. Trees clean. Heads: mr-mantle d8689125, mr-boss 9ed43eb5,
mr-marble bc51799a, mr-l10n 51ec798. First: `OrderSettlement.js` `unneeded` lets a declined or cancelled payment count as cover, so a card that is still needed is
released (shown). Then: the page's "Cancel what is left" and a rejected, partly shipped order release nothing and raise no alert; the daily job can run
out of time before it releases, and should look a payment up before it releases it. The user has decided (O19): on a completed
order nothing is released unless it was paid another way and is fully paid (captured or received is enough; it need not be settled, cleared or reconciled). So the review's fix for its points 2 to 4 is made with that condition, not for every completed order. Probes in `briefs/probes/release/` fail on purpose; the result is in the error text.
One failure of `OrderSettlement` "two changes of one order at once" (1 in 14 runs) is not explained: 60 more runs of its cases did not fail.

**Returns, billing and locks** (`OTC-batch17-report3.md`; all 20 points in `OTC-batch17-plan.md`): most of it built, not reviewed. Trees clean. Heads: mr-mantle 9516dd41,
mr-boss 91fa80c3. Point 17 (approving past the approval) is on master already. Left: 5, 13 and 18 (designs in the plan, no code), 7 (cut lines in the random run; drop it if
nothing is found). To run: the wide mr-mantle run again (its 3 failures are fixed, but it was not repeated), mr-boss and mr-marble since the last locks, `work/Event*`, `marketing`, `product/Shop*`,
mr-pass, the filtered specs, the lints. Then a review; the report says where to look hardest. One to weigh: an invoice of an order or shipment now holds
the organization's lock while a card gateway answers. Probes: `briefs/probes/returns/README*`, with `MOQUI=/mnt/bigdisk/worktrees/briefs/bin/moqui-master`.

All agents of the session that wrote this have stopped, and every `otc-*` checkout is free.

## Order of what is left

1. For each piece: finish it, merge local master into it, a review by an agent that did not write it, fixes, then land it (below).
   The release on cancel and the locks of batch 17 both take locks on payments: land one, then merge it into the other and run both sets of at-once probes.
2. `OTC-end-notes.md`: small leftovers and two questions for the user. The likely ones for 0.1.0: `gate3_browser` failures, focus after a save, the screen lint and `<custom-fields>`, packing a kit for a sister company's order, a parent moved between projects ending read-only plan items.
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

- Authorize.Net in a sandbox before card entry is used with real customers, and real replies from Gmail, Outlook and Apple Mail before mail answers are turned on ([Testing-Needed](Testing-Needed.md)). PayTrace's card fields stay off in production until they have a host name of their own.
- Decisions made for them that they may change: O17, O18, T11, T12, F11. Settled by them on 2026-12-24: an employee's custom fields belong to the employment, not the person (F11), and what is released on a completed order (O19).
- Answered by them on 2026-12-24: authorizations on orders cancelled earlier are released by the daily job after a look-up at the gateway.
