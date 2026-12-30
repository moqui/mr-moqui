-------------------------- MODULE DurableStep --------------------------
(* One durable step of a run, with database steps and external steps.
   The executor runs under a generation; a crash or lease loss starts a new one.

   Database step: the result and its writes commit in one transaction under the
   current generation, so the result commits once.

   External step: commit Prepared, then Dispatching, then send to the destination.
   The reply can be lost (the outcome is ambiguous). On recovery of Dispatching,
   send again only when the destination deduplicates by the operation key.
   Otherwise park the step in Stuck.

   Safety: the result commits at most once, replay returns the stored result, and
   the destination applies the effect at most once. *)
EXTENDS Naturals

CONSTANTS Dedup, MaxGen, MaxSends, Results

VARIABLES
    gen,        \* current executor generation
    state,      \* "new" | "prepared" | "dispatching" | "done" | "stuck"
    result,     \* stored result, or "none"
    commitsN,   \* number of result commits
    sends,      \* sends to the destination
    applied,    \* times the destination applied the effect
    reply,      \* reply in flight to the executor: "none" or a result
    replayed,   \* result returned by the last replay, or "none"
    destResult  \* the outcome the destination stored for the key, or "none"

vars == <<gen, state, result, commitsN, sends, applied, reply, replayed, destResult>>

Init ==
    /\ gen = 1 /\ state = "new" /\ result = "none" /\ commitsN = 0
    /\ sends = 0 /\ applied = 0 /\ reply = "none" /\ replayed = "none" /\ destResult = "none"

\* Database step: one transaction writes and stores the result.
DbStep ==
    /\ state = "new"
    /\ \E r \in Results :
        /\ state' = "done" /\ result' = r /\ commitsN' = commitsN + 1
    /\ UNCHANGED <<gen, sends, applied, reply, replayed, destResult>>

Prepare ==
    /\ state = "new" /\ state' = "prepared"
    /\ UNCHANGED <<gen, result, commitsN, sends, applied, reply, replayed, destResult>>

Dispatch ==
    /\ state = "prepared" /\ state' = "dispatching"
    /\ UNCHANGED <<gen, result, commitsN, sends, applied, reply, replayed, destResult>>

\* Send to the destination. Send again after a lost reply only when the destination deduplicates.
\* A deduplicating destination applies the key once and returns its stored outcome.
Send ==
    /\ state = "dispatching" /\ sends < MaxSends /\ reply = "none"
    /\ sends = 0 \/ Dedup
    /\ sends' = sends + 1
    /\ IF Dedup /\ destResult # "none"
         THEN /\ reply' = destResult /\ UNCHANGED <<applied, destResult>>
         ELSE /\ applied' = applied + 1
              /\ \E r \in Results : reply' = r /\ destResult' = r
    /\ UNCHANGED <<gen, state, result, commitsN, replayed>>

\* The reply reaches the executor, which commits the result.
Settle ==
    /\ state = "dispatching" /\ reply # "none"
    /\ state' = "done" /\ result' = reply /\ commitsN' = commitsN + 1 /\ reply' = "none"
    /\ UNCHANGED <<gen, sends, applied, replayed, destResult>>

\* A crash or lease loss: the reply is lost and a new generation takes over.
Crash ==
    /\ gen < MaxGen /\ state \notin {"done", "stuck"}
    /\ gen' = gen + 1 /\ reply' = "none"
    /\ UNCHANGED <<state, result, commitsN, sends, applied, replayed, destResult>>

\* Recovery of Dispatching after a crash, when a send may have applied.
\* Send again only with destination deduplication. Otherwise park in Stuck.
Recover ==
    /\ state = "dispatching" /\ reply = "none" /\ sends > 0
    /\ ~Dedup
    /\ state' = "stuck"
    /\ UNCHANGED <<gen, result, commitsN, sends, applied, reply, replayed, destResult>>

\* Replay of a finished step returns the stored result and runs nothing.
Replay ==
    /\ state = "done"
    /\ replayed' = result
    /\ UNCHANGED <<gen, state, result, commitsN, sends, applied, reply, destResult>>

Next == DbStep \/ Prepare \/ Dispatch \/ Send \/ Settle \/ Crash \/ Recover \/ Replay

Spec == Init /\ [][Next]_vars

ResultOnce == commitsN <= 1
ReplayReturnsStored == replayed # "none" => replayed = result
EffectAtMostOnce == applied <= 1
StoredMatchesDestination == (state = "done" /\ sends > 0) => result = destResult
StuckOnlyWhenAmbiguous == state = "stuck" => (sends > 0 /\ ~Dedup)

\* Witnesses: each is meant to be violated, which shows TLC reached the case.
NeverStuck == state # "stuck"
NeverDuplicateDelivery == sends <= 1
NeverDone == state # "done"
=============================================================================
