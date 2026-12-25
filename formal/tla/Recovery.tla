------------------------------ MODULE Recovery ------------------------------
(* `hoppin run --recoverable` and `--resume`
   (crates/hoppin-engine/src/recovery.rs).

   The captured rows are saved first and ready.json last. Applying them
   writes each output's rows and its marker in one destination transaction;
   the marker is the ledger's primary key. Resume can stop anywhere and can
   be started more than once, also at the same time. *)
EXTENDS Integers, FiniteSets

CONSTANTS Resumers, Outputs, MaxCrashes,
          BUG  \* "none", "marker-separate", "no-unique-marker",
               \* "ready-before-files"

VARIABLES captured, ready, written, marker, pc, todo, crashes

vars == <<captured, ready, written, marker, pc, todo, crashes>>

Init == /\ captured = {}
        /\ ready = FALSE
        /\ written = [o \in Outputs |-> 0]
        /\ marker = {}
        /\ pc = [r \in Resumers |-> "idle"]
        /\ todo = [r \in Resumers |-> CHOOSE o \in Outputs : TRUE]
        /\ crashes = 0

Capture(o) ==
    /\ ~ready /\ o \notin captured
    /\ captured' = captured \cup {o}
    /\ UNCHANGED <<ready, written, marker, pc, todo, crashes>>

Ready ==
    /\ ~ready
    /\ IF BUG = "ready-before-files" THEN TRUE ELSE captured = Outputs
    /\ ready' = TRUE
    /\ UNCHANGED <<captured, written, marker, pc, todo, crashes>>

(* Look the marker up (committed_identity). *)
Look(r, o) ==
    /\ ready /\ pc[r] = "idle"
    /\ o \notin marker
    /\ todo' = [todo EXCEPT ![r] = o]
    /\ pc' = [pc EXCEPT ![r] = "write"]
    /\ UNCHANGED <<captured, ready, written, marker, crashes>>

(* Writes the captured rows of one output (none if the file is missing). *)
Rows(o) == IF o \in captured THEN 1 ELSE 0

Commit(r) ==
    /\ pc[r] = "write"
    /\ BUG # "marker-separate"
    /\ LET o == todo[r] IN
       IF o \in marker /\ BUG # "no-unique-marker"
       THEN UNCHANGED <<written, marker>>   \* primary key: rolled back
       ELSE /\ written' = [written EXCEPT ![o] = @ + Rows(o)]
            /\ marker' = marker \cup {o}
    /\ pc' = [pc EXCEPT ![r] = "idle"]
    /\ UNCHANGED <<captured, ready, todo, crashes>>

(* Broken design: rows commit, then the marker. *)
CommitSeparate(r) ==
    /\ BUG = "marker-separate"
    /\ \/ /\ pc[r] = "write"
          /\ written' = [written EXCEPT ![todo[r]] = @ + Rows(todo[r])]
          /\ pc' = [pc EXCEPT ![r] = "mark"]
          /\ UNCHANGED marker
       \/ /\ pc[r] = "mark"
          /\ marker' = marker \cup {todo[r]}
          /\ pc' = [pc EXCEPT ![r] = "idle"]
          /\ UNCHANGED written
    /\ UNCHANGED <<captured, ready, todo, crashes>>

Crash(r) ==
    /\ pc[r] # "idle"
    /\ crashes < MaxCrashes
    /\ crashes' = crashes + 1
    /\ pc' = [pc EXCEPT ![r] = "idle"]
    /\ UNCHANGED <<captured, ready, written, marker, todo>>

Next == \/ \E o \in Outputs : Capture(o)
        \/ Ready
        \/ \E r \in Resumers, o \in Outputs : Look(r, o)
        \/ \E r \in Resumers : Commit(r) \/ CommitSeparate(r) \/ Crash(r)

Spec == /\ Init /\ [][Next]_vars
        /\ WF_vars(Ready)
        /\ \A o \in Outputs : WF_vars(Capture(o))
        /\ \A r \in Resumers :
              /\ \A o \in Outputs : WF_vars(Look(r, o))
              /\ WF_vars(Commit(r)) /\ WF_vars(CommitSeparate(r))

-----------------------------------------------------------------------------
(* An output is never written twice. *)
AtMostOnce == \A o \in Outputs : written[o] <= 1

(* A marker means the rows are there. *)
MarkerMeansWritten == \A o \in marker : written[o] >= 1

(* Once crashes stop, every output is written. *)
EventuallyAll == <>(\A o \in Outputs : written[o] >= 1)
=============================================================================
