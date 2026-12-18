---------------------------- MODULE Lease ----------------------------
(* The job lock with generations (service/job_lease.rs, ServiceJobRunLock).
   Workers take the lock for one run, renew it and commit step results under it.
   The database owns time (now) and the lock row. A worker has its own view of
   when its lease ends, which can be wrong: a renewal can be lost, and its clock
   can lag the database clock by up to Skew ticks.

   Safety: a worker commits only under the current generation, so no commit from
   an older generation follows a commit from a newer one.
   With Fenced = FALSE (the commit skips the generation check) TLC finds a stale
   commit, which shows the check is what keeps the invariant. *)
EXTENDS Naturals, Sequences

CONSTANTS Workers, LeaseTicks, Skew, MaxTime, MaxGen, MaxCommits, Fenced
None == "none"

VARIABLES
    now,        \* database time
    lock,       \* [owner, gen, exp]: the lock row
    view,       \* view[w] = [gen, exp]: what worker w believes it holds
    commits,    \* sequence of [w, gen, cur]: cur is the lock generation at commit
    refused     \* number of commits the database refused

vars == <<now, lock, view, commits, refused>>

Init ==
    /\ now = 0
    /\ lock = [owner |-> None, gen |-> 0, exp |-> 0]
    /\ view = [w \in Workers |-> [gen |-> 0, exp |-> 0]]
    /\ commits = <<>>
    /\ refused = 0

Tick == now < MaxTime /\ now' = now + 1 /\ UNCHANGED <<lock, view, commits, refused>>

\* Take the lock when it is free or expired. Takeover keeps the run and adds a generation.
Acquire(w) ==
    /\ lock.owner = None \/ now >= lock.exp
    /\ lock.gen < MaxGen
    /\ lock' = [owner |-> w, gen |-> lock.gen + 1, exp |-> now + LeaseTicks]
    /\ view' = [view EXCEPT ![w] = [gen |-> lock.gen + 1, exp |-> now + LeaseTicks]]
    /\ UNCHANGED <<now, commits, refused>>

\* Renewal checks owner, generation and expiry in the database.
Renew(w) ==
    /\ lock.owner = w /\ lock.gen = view[w].gen /\ now < lock.exp
    /\ lock' = [lock EXCEPT !.exp = now + LeaseTicks]
    /\ view' = [view EXCEPT ![w].exp = now + LeaseTicks]
    /\ UNCHANGED <<now, commits, refused>>

\* The renewal reply is lost the other way: the worker believes it renewed, the row did not change.
RenewLost(w) ==
    /\ view[w].gen > 0
    /\ view' = [view EXCEPT ![w].exp = now + LeaseTicks]
    /\ UNCHANGED <<now, lock, commits, refused>>

\* The worker commits while its own (lagging) clock says the lease holds.
\* The database transaction checks the generation and expiry when Fenced.
Commit(w) ==
    /\ Len(commits) + refused < MaxCommits
    /\ view[w].gen > 0
    /\ \E lag \in 0..Skew : now - lag < view[w].exp   \* the worker's clock reads now - lag
    /\ IF ~Fenced \/ (lock.owner = w /\ lock.gen = view[w].gen /\ now < lock.exp)
         THEN /\ commits' = Append(commits, [w |-> w, gen |-> view[w].gen, cur |-> lock.gen])
              /\ UNCHANGED refused
         ELSE /\ refused' = refused + 1
              /\ UNCHANGED commits
    /\ UNCHANGED <<now, lock, view>>

\* A crash: the worker forgets its lease. The row expires on its own.
Crash(w) ==
    /\ view[w].gen > 0
    /\ view' = [view EXCEPT ![w] = [gen |-> 0, exp |-> 0]]
    /\ UNCHANGED <<now, lock, commits, refused>>

Next ==
    \/ Tick
    \/ \E w \in Workers : Acquire(w) \/ Renew(w) \/ RenewLost(w) \/ Commit(w) \/ Crash(w)

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ now \in 0..MaxTime
    /\ lock.gen \in 0..MaxGen
    /\ refused \in Nat

\* Every commit is under the current generation.
NoStaleCommit == \A i \in 1..Len(commits) : commits[i].gen = commits[i].cur

\* Generations of commits never go back.
CommitsMonotonic == \A i, j \in 1..Len(commits) : i < j => commits[i].gen <= commits[j].gen

\* Witnesses: each is meant to be violated, which shows TLC reached the case.
NoTakeover == ~(\E i, j \in 1..Len(commits) : commits[i].gen < commits[j].gen)
NoRefusal == refused = 0
=============================================================================
