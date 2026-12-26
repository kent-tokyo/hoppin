----------------------------- MODULE Scheduler -----------------------------
(* The schedules of `hoppin serve` (crates/hoppin-server/src/schedule/tick.rs).

   Turns are numbered; `due` is the latest turn whose time has come and
   `next` is the turn saved as next_at. Every server on one history file
   ticks: it reads next_at, and for a due turn takes it (moves next_at on,
   only if it still has the value read) together with the record of the turn
   (the run's history row, or why there is no run), and then starts the run.
   A server can stop at any point and be started again; saving can fail.
   A server whose previous run is still going skips the turn. *)
EXTENDS Integers, FiniteSets

CONSTANTS Servers, Turns, MaxFaults,
          BUG  \* "none", "start-then-save", "no-compare",
               \* "claim-then-record", "skip-unrecorded"

VARIABLES due, next, starts, pc, seen, faults,
          rec,      \* what history says of a turn
          running   \* this server's previous run is still going

vars == <<due, next, starts, pc, seen, faults, rec, running>>

Init == /\ due = 0
        /\ next = 1
        /\ starts = [t \in 1..Turns |-> 0]
        /\ pc = [s \in Servers |-> "idle"]
        /\ seen = [s \in Servers |-> 1]
        /\ faults = 0
        /\ rec = [t \in 1..Turns |-> "none"]
        /\ running = [s \in Servers |-> FALSE]

Time == /\ due < Turns /\ due' = due + 1
        /\ UNCHANGED <<next, starts, pc, seen, faults, rec, running>>

Tick(s) ==
    /\ pc[s] = "idle" /\ next <= due
    /\ seen' = [seen EXCEPT ![s] = next]
    /\ pc' = [pc EXCEPT ![s] = IF BUG = "start-then-save" THEN "start" ELSE "claim"]
    /\ UNCHANGED <<due, next, starts, faults, rec, running>>

(* The record of a claim: a run (or a skip) for the turn read, "missed" for
   the later turns that the new next_at passes over. *)
Noted(s, first) ==
    [t \in 1..Turns |->
        IF t = seen[s] THEN first
        ELSE IF t > seen[s] /\ t <= due THEN "missed"
        ELSE rec[t]]

(* UPDATE ... SET next_at = ? WHERE id = ? AND next_at = ?, and in the same
   transaction the record. *)
Claim(s) ==
    /\ pc[s] = "claim"
    /\ IF next = seen[s] \/ BUG = "no-compare"
       THEN /\ next' = due + 1
            /\ IF running[s]
               THEN /\ pc' = [pc EXCEPT ![s] = "idle"]
                    /\ rec' = IF BUG = "skip-unrecorded" THEN rec
                              ELSE Noted(s, "skipped")
               ELSE /\ pc' = [pc EXCEPT ![s] = "start"]
                    /\ rec' = IF BUG = "claim-then-record" THEN rec
                              ELSE Noted(s, "run")
       ELSE /\ pc' = [pc EXCEPT ![s] = "idle"]
            /\ UNCHANGED <<next, rec>>
    /\ UNCHANGED <<due, starts, seen, faults, running>>

Start(s) ==
    /\ pc[s] = "start"
    /\ starts' = [starts EXCEPT ![seen[s]] = @ + 1]
    /\ rec' = IF BUG = "claim-then-record" THEN Noted(s, "run") ELSE rec
    /\ running' = [running EXCEPT ![s] = TRUE]
    /\ pc' = [pc EXCEPT ![s] = IF BUG = "start-then-save" THEN "save" ELSE "idle"]
    /\ UNCHANGED <<due, next, seen, faults>>

Finish(s) ==
    /\ running[s]
    /\ running' = [running EXCEPT ![s] = FALSE]
    /\ UNCHANGED <<due, next, starts, pc, seen, faults, rec>>

Save(s) ==
    /\ pc[s] = "save"
    /\ next' = due + 1
    /\ pc' = [pc EXCEPT ![s] = "idle"]
    /\ rec' = Noted(s, "run")
    /\ UNCHANGED <<due, starts, seen, faults, running>>

(* The process stops, or the write fails: the tick is abandoned. *)
Fault(s) ==
    /\ pc[s] # "idle" /\ faults < MaxFaults
    /\ faults' = faults + 1
    /\ pc' = [pc EXCEPT ![s] = "idle"]
    /\ UNCHANGED <<due, next, starts, seen, rec, running>>

Next == Time \/ \E s \in Servers :
          Tick(s) \/ Claim(s) \/ Start(s) \/ Finish(s) \/ Save(s) \/ Fault(s)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* One scheduled turn never runs twice. A server that stops between taking a
   turn and starting it loses the run, but not the record of it. *)
AtMostOnce == \A t \in 1..Turns : starts[t] <= 1

(* A turn that next_at has passed is in history: as a run, skipped or missed.
   (The broken "claim-then-record" order has it in no record once a server
   stops; while the server is still on its way it does not count.) *)
NoSilentLoss ==
    \A t \in 1..Turns :
        t < next => \/ rec[t] # "none"
                    \/ \E s \in Servers : pc[s] = "start" /\ seen[s] <= t
=============================================================================
