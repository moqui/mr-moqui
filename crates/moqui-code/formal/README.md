# crates/moqui-code/formal

TLA+ models of durable services. TLC checks them. Change a model and the code it describes in one commit.

| Model | Code | What TLC checks |
|---|---|---|
| `Lease.tla` | `../moqui-core/src/service/job_lease.rs` | A worker commits only under the current lock generation, with lost renewals, crashes and up to one tick of clock lag. Commit generations never go back. |
| `DurableStep.tla` | `src/durable.rs` | A step result commits once. Replay returns the stored result. An external effect applies at most once. A lost outcome is sent again only to a deduplicating destination; otherwise the step parks in `Stuck`. |

```sh
crates/moqui-code/formal/check.sh
```

The script gets the pinned `tla2tools.jar` (1.7.4, checked by sha256) into `~/.cache/moqui-formal`. It needs Java 11 or later. TLC runs in a user scope capped at 1 GiB, with a 512 MiB heap and two workers.

## Configurations

| File | Must |
|---|---|
| `Lease.cfg` | pass: `TypeOK`, `NoStaleCommit`, `CommitsMonotonic` |
| `Lease-unfenced.cfg` | violate `NoStaleCommit`: without the generation check a stale worker commits |
| `Lease-takeover.cfg`, `Lease-refusal.cfg` | violate `NoTakeover`, `NoRefusal`: TLC reached takeover and a refused commit |
| `DurableStep.cfg`, `DurableStep-nodedup.cfg` | pass: `ResultOnce`, `ReplayReturnsStored`, `EffectAtMostOnce`, `StoredMatchesDestination`, `StuckOnlyWhenAmbiguous` |
| `DurableStep-stuck.cfg`, `-duplicate.cfg`, `-done.cfg` | violate `NeverStuck`, `NeverDuplicateDelivery`, `NeverDone`: TLC reached each case |

Bounds: two workers, lease of 2 ticks, 5 ticks of time, 3 generations, 3 commits; one step, 3 generations, 3 sends, 2 results.
