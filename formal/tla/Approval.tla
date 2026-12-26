------------------------------ MODULE Approval ------------------------------
(* Approving a proposed change (crates/hoppin-server/src/approval.rs).

   An administrator takes an open proposal (it is `applying`), writes the
   file if it is still the version the change was made to (or already holds
   the change), and only then records it as approved. The server can stop at
   any point; opening the history again turns `applying` back into `open`.
   Someone with a shell can change the file at any time. *)
EXTENDS Integers

CONSTANTS Admins, MaxStops,
          BUG  \* "none", "mark-first", "no-reopen", "no-version-check"

VARIABLES status,      \* "open", "applying", "approved"
          file,        \* "base", "new" (the proposed text), "other"
          pc, stops,
          written,     \* ghost: the proposal reached the file
          overwrote    \* ghost: someone's other change was written over

vars == <<status, file, pc, stops, written, overwrote>>

Init == /\ status = "open" /\ file = "base"
        /\ pc = [a \in Admins |-> "idle"]
        /\ stops = 0 /\ written = FALSE /\ overwrote = FALSE

Claim(a) ==
    /\ pc[a] = "idle" /\ status = "open"
    /\ status' = IF BUG = "mark-first" THEN "approved" ELSE "applying"
    /\ pc' = [pc EXCEPT ![a] = "write"]
    /\ UNCHANGED <<file, stops, written, overwrote>>

(* Read, compare and replace are under one lock. *)
Write(a) ==
    /\ pc[a] = "write"
    /\ IF file \in {"base", "new"} \/ BUG = "no-version-check"
       THEN /\ file' = "new" /\ written' = TRUE
            /\ overwrote' = (overwrote \/ file = "other")
            /\ pc' = [pc EXCEPT ![a] = "record"]
       ELSE /\ pc' = [pc EXCEPT ![a] = "back"]
            /\ UNCHANGED <<file, written, overwrote>>
    /\ UNCHANGED <<status, stops>>

Record(a) ==
    /\ pc[a] \in {"record", "back"}
    /\ status' = IF pc[a] = "record" THEN "approved" ELSE "open"
    /\ pc' = [pc EXCEPT ![a] = "idle"]
    /\ UNCHANGED <<file, stops, written, overwrote>>

Shell == /\ file # "other" /\ file' = "other"
         /\ UNCHANGED <<status, pc, stops, written, overwrote>>

(* The server stops and is started again. *)
Stop == /\ stops < MaxStops /\ stops' = stops + 1
        /\ pc' = [a \in Admins |-> "idle"]
        /\ status' = IF status = "applying" /\ BUG # "no-reopen" THEN "open"
                     ELSE status
        /\ UNCHANGED <<file, written, overwrote>>

Next == Shell \/ Stop \/ \E a \in Admins : Claim(a) \/ Write(a) \/ Record(a)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
ApprovedMeansWritten == status = "approved" => written

NeverStuck == (\A a \in Admins : pc[a] = "idle") => status # "applying"

NoOverwrite == ~overwrote
=============================================================================
