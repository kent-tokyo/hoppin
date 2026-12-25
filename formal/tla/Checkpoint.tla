----------------------------- MODULE Checkpoint -----------------------------
(* The ordinary incremental run: a state file next to the pipeline
   (crates/hoppin-engine/src/checkpoint.rs, runner.rs, graph.rs).

   A run reads the saved mark, reads the rows after it, commits its outputs
   one after another and only then saves the last row read as the new mark.
   A run can stop at any point. Several processes may run the same pipeline
   at once (nothing locks the state file). Rows arrive in increasing order. *)
EXTENDS Integers, FiniteSets

CONSTANTS Runs, Outputs, MaxPos, MaxCrashes,
          UPSERT,  \* TRUE: outputs are upserts; FALSE: outputs append
          BUG      \* "none", "mark-first", "mark-after-first-output",
                   \* "mark-is-source-max"

VARIABLES source, dest, mark, pc, rows, since, todo, crashes

vars == <<source, dest, mark, pc, rows, since, todo, crashes>>
Pos == 1..MaxPos

Max(S) == CHOOSE x \in S : \A y \in S : y <= x

Init == /\ source = {}
        /\ dest = [o \in Outputs |-> [p \in Pos |-> 0]]
        /\ mark = 0
        /\ pc = [r \in Runs |-> "idle"]
        /\ rows = [r \in Runs |-> {}]
        /\ since = [r \in Runs |-> 0]
        /\ todo = [r \in Runs |-> {}]
        /\ crashes = 0

Arrive(p) ==
    /\ IF source = {} THEN TRUE ELSE p > Max(source)
    /\ source' = source \cup {p}
    /\ UNCHANGED <<dest, mark, pc, rows, since, todo, crashes>>

Read(r) ==
    /\ pc[r] = "idle"
    /\ LET new == {p \in source : p > mark}
       IN /\ new # {}
          /\ rows' = [rows EXCEPT ![r] = new]
    /\ since' = [since EXCEPT ![r] = mark]
    /\ todo' = [todo EXCEPT ![r] = Outputs]
    /\ pc' = [pc EXCEPT ![r] = "commit"]
    /\ UNCHANGED <<source, dest, mark, crashes>>

(* What the run saves: the last row it read, never before the old mark. *)
Next_(r) == IF BUG = "mark-is-source-max" THEN Max(source)
            ELSE Max(rows[r] \cup {since[r]})

Write(r, o) ==
    dest' = [dest EXCEPT ![o] =
               [p \in Pos |-> IF p \in rows[r]
                              THEN (IF UPSERT THEN 1 ELSE @[p] + 1)
                              ELSE @[p]]]

Commit(r) ==
    /\ pc[r] = "commit"
    /\ IF todo[r] = {}
       THEN /\ pc' = [pc EXCEPT ![r] = "save"]
            /\ UNCHANGED <<dest, todo>>
       ELSE \E o \in todo[r] :
              /\ Write(r, o)
              /\ todo' = [todo EXCEPT ![r] = @ \ {o}]
              /\ UNCHANGED pc
    /\ IF \/ (BUG = "mark-first" /\ todo[r] = Outputs)
          \/ (BUG = "mark-after-first-output"
              /\ Cardinality(todo'[r]) = Cardinality(Outputs) - 1)
       THEN mark' = Next_(r)
       ELSE UNCHANGED mark
    /\ UNCHANGED <<source, rows, since, crashes>>

Save(r) ==
    /\ pc[r] = "save"
    /\ mark' = Next_(r)
    /\ pc' = [pc EXCEPT ![r] = "idle"]
    /\ UNCHANGED <<source, dest, rows, since, todo, crashes>>

Crash(r) ==
    /\ pc[r] # "idle"
    /\ crashes < MaxCrashes
    /\ crashes' = crashes + 1
    /\ pc' = [pc EXCEPT ![r] = "idle"]
    /\ UNCHANGED <<source, dest, mark, rows, since, todo>>

(* Appends can pile up without end when runs keep failing. *)
Bounded == \A o \in Outputs : \A p \in Pos : dest[o][p] <= 3

Next == \/ \E p \in Pos \ source : Arrive(p)
        \/ \E r \in Runs : Read(r) \/ Commit(r) \/ Save(r) \/ Crash(r)

Spec == Init /\ [][Next]_vars /\ \A r \in Runs : WF_vars(Read(r)) /\ WF_vars(Commit(r)) /\ WF_vars(Save(r))

-----------------------------------------------------------------------------
TypeOK == mark \in 0..MaxPos

(* Every row at or before the saved mark is in every output. *)
NoLoss == \A o \in Outputs : \A p \in source : p <= mark => dest[o][p] >= 1

NoDuplicate == \A o \in Outputs : \A p \in Pos : dest[o][p] <= 1

(* Once crashes stop, every row reaches every output. *)
EventuallyLoaded ==
    \A p \in Pos : (p \in source) ~> (\A o \in Outputs : dest[o][p] >= 1)
=============================================================================
