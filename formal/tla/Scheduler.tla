----------------------------- MODULE Scheduler -----------------------------
(* The schedules of `hoppin serve` (crates/hoppin-server/src/schedule.rs).

   Turns are numbered; `due` is the latest turn whose time has come and
   `next` is the turn saved as next_at. Every server on one history file
   ticks: it reads next_at, and for a due turn takes it (moves next_at on,
   only if it still has the value read) and then starts the run. A server
   can stop at any point and be started again; saving can fail. *)
EXTENDS Integers, FiniteSets

CONSTANTS Servers, Turns, MaxFaults,
          BUG  \* "none", "start-then-save", "no-compare"

VARIABLES due, next, starts, pc, seen, faults

vars == <<due, next, starts, pc, seen, faults>>

Init == /\ due = 0
        /\ next = 1
        /\ starts = [t \in 1..Turns |-> 0]
        /\ pc = [s \in Servers |-> "idle"]
        /\ seen = [s \in Servers |-> 1]
        /\ faults = 0

Time == /\ due < Turns /\ due' = due + 1
        /\ UNCHANGED <<next, starts, pc, seen, faults>>

Tick(s) ==
    /\ pc[s] = "idle" /\ next <= due
    /\ seen' = [seen EXCEPT ![s] = next]
    /\ pc' = [pc EXCEPT ![s] = IF BUG = "start-then-save" THEN "start" ELSE "claim"]
    /\ UNCHANGED <<due, next, starts, faults>>

(* UPDATE ... SET next_at = ? WHERE id = ? AND next_at = ? *)
Claim(s) ==
    /\ pc[s] = "claim"
    /\ IF next = seen[s] \/ BUG = "no-compare"
       THEN /\ next' = due + 1
            /\ pc' = [pc EXCEPT ![s] = "start"]
       ELSE /\ pc' = [pc EXCEPT ![s] = "idle"]
            /\ UNCHANGED next
    /\ UNCHANGED <<due, starts, seen, faults>>

Start(s) ==
    /\ pc[s] = "start"
    /\ starts' = [starts EXCEPT ![seen[s]] = @ + 1]
    /\ pc' = [pc EXCEPT ![s] = IF BUG = "start-then-save" THEN "save" ELSE "idle"]
    /\ UNCHANGED <<due, next, seen, faults>>

Save(s) ==
    /\ pc[s] = "save"
    /\ next' = due + 1
    /\ pc' = [pc EXCEPT ![s] = "idle"]
    /\ UNCHANGED <<due, starts, seen, faults>>

(* The process stops, or the write fails: the tick is abandoned. *)
Fault(s) ==
    /\ pc[s] # "idle" /\ faults < MaxFaults
    /\ faults' = faults + 1
    /\ pc' = [pc EXCEPT ![s] = "idle"]
    /\ UNCHANGED <<due, next, starts, seen>>

Next == Time \/ \E s \in Servers :
          Tick(s) \/ Claim(s) \/ Start(s) \/ Save(s) \/ Fault(s)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* One scheduled turn never runs twice. It may be lost when a server stops
   between taking it and starting it (the run would have been cut off
   anyway). *)
AtMostOnce == \A t \in 1..Turns : starts[t] <= 1
=============================================================================
