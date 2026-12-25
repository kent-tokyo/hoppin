-------------------------- MODULE SnowflakeReplace --------------------------
(* Replacing exact tuples from staged files
   (crates/hoppin-engine/src/snowflake_staged_replace.rs).

   The target holds rows inside the replaced scope (by the file version they
   came from) and rows outside it. A run loads a work table, then deletes
   the scope and inserts the work rows in one transaction. A statement can
   fail, and the answer to COMMIT can be lost. The user runs again until a
   run reports success. Snowflake transactions are assumed atomic. *)
EXTENDS Integers

CONSTANTS Rows, MaxFaults,
          BUG  \* "none", "no-transaction", "no-delete", "says-aborted"

VARIABLES old, new, outside, pc, report, faults

vars == <<old, new, outside, pc, report, faults>>

Init == /\ old = Rows /\ new = 0 /\ outside = 1
        /\ pc = "start" /\ report = "none" /\ faults = 0

Begin == /\ pc = "start" /\ report # "ok"
         /\ pc' = "load" /\ report' = "none"
         /\ UNCHANGED <<old, new, outside, faults>>

Load == /\ pc = "load" /\ pc' = "delete"
        /\ UNCHANGED <<old, new, outside, report, faults>>

(* Without a transaction each statement is visible at once. *)
Delete ==
    /\ pc = "delete" /\ pc' = "insert"
    /\ IF BUG = "no-transaction" THEN old' = 0 /\ new' = 0
       ELSE UNCHANGED <<old, new>>
    /\ UNCHANGED <<outside, report, faults>>

Insert ==
    /\ pc = "insert" /\ pc' = "commit"
    /\ IF BUG = "no-transaction" THEN new' = new + Rows ELSE UNCHANGED new
    /\ UNCHANGED <<old, outside, report, faults>>

Apply == IF BUG = "no-transaction" THEN UNCHANGED <<old, new>>
         ELSE IF BUG = "no-delete" THEN new' = new + Rows /\ UNCHANGED old
         ELSE new' = Rows /\ old' = 0

Commit == /\ pc = "commit" /\ Apply
          /\ pc' = "start" /\ report' = "ok"
          /\ UNCHANGED <<outside, faults>>

(* A statement before COMMIT fails: ROLLBACK. *)
Fail == /\ pc \in {"load", "delete", "insert"} /\ faults < MaxFaults
        /\ faults' = faults + 1
        /\ pc' = "start" /\ report' = "aborted"
        /\ UNCHANGED <<old, new, outside>>

(* The answer to COMMIT is lost; it may or may not have happened. *)
Lost == /\ pc = "commit" /\ faults < MaxFaults
        /\ faults' = faults + 1
        /\ \/ Apply \/ UNCHANGED <<old, new>>
        /\ pc' = "start"
        /\ report' = IF BUG = "says-aborted" THEN "aborted" ELSE "unknown"
        /\ UNCHANGED outside

Next == Begin \/ Load \/ Delete \/ Insert \/ Commit \/ Fail \/ Lost

Spec == Init /\ [][Next]_vars /\ WF_vars(Begin) /\ WF_vars(Load)
        /\ WF_vars(Delete) /\ WF_vars(Insert) /\ WF_vars(Commit)

-----------------------------------------------------------------------------
(* The scope holds the whole old version or the whole new one. *)
WholeVersion == <<old, new>> \in {<<Rows, 0>>, <<0, Rows>>}

OutsideKept == outside = 1

(* A COMMIT whose answer is lost is never reported as aborted. *)
AbortedMeansUnchanged ==
    [][report' = "aborted" /\ pc = "commit" => FALSE]_vars

EventuallyReplaced == <>(new = Rows /\ old = 0)
=============================================================================
