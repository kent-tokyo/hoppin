------------------------------ MODULE Promote ------------------------------
(* Applying a bundle (crates/hoppin-server/src/promote.rs, `write`): the
   files are written one after another, and when one cannot be written those
   before it are put back.

   Not covered: a stop of the server in the middle, which leaves the files
   written so far (checking the bundle again shows what is left). *)
EXTENDS Integers

CONSTANTS Files,   \* how many
          BUG      \* "none", "no-rollback"

VARIABLES n,        \* files that hold the new text: 1..n
          state     \* "writing", "undoing", "done", "refused"

vars == <<n, state>>

Init == n = 0 /\ state = "writing"

Write == /\ state = "writing" /\ n < Files
         /\ n' = n + 1 /\ UNCHANGED state

Done == /\ state = "writing" /\ n = Files
        /\ state' = "done" /\ UNCHANGED n

Fail == /\ state = "writing" /\ n < Files
        /\ state' = IF BUG = "no-rollback" THEN "refused" ELSE "undoing"
        /\ UNCHANGED n

Undo == /\ state = "undoing"
        /\ IF n > 0 THEN n' = n - 1 /\ UNCHANGED state
           ELSE state' = "refused" /\ UNCHANGED n

Next == Write \/ Done \/ Fail \/ Undo

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
AllOrNone == /\ state = "done" => n = Files
             /\ state = "refused" => n = 0
=============================================================================
