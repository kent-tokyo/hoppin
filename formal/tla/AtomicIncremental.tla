------------------------- MODULE AtomicIncremental -------------------------
(* `hoppin run --atomic-incremental` (crates/hoppin-engine/src/incremental.rs).

   Workers are processes running the same named job. A worker reads the
   latest ledger record (sequence, position), reads one page of the source
   after that position and commits the page and the record with sequence+1
   in one destination transaction. The ledger's primary key on the marker
   rejects a second record with the same sequence. A worker can stop at any
   point.

   With a lookback (Lookback > 0) a run first fixes a window (previous
   watermark H, upper bound U) in a record of its own, then pages through
   (H - Lookback, U] and, on the last page, saves U as the watermark.

   Source positions are integers. Without a lookback, new rows arrive in
   increasing order (a documented requirement). With one, a row may also
   arrive up to Lookback behind the largest existing position. *)
EXTENDS Integers, FiniteSets, Sequences

CONSTANTS Workers, MaxPos, Batch, Lookback, MaxCrashes,
          BUG    \* "none", "ledger-first", "no-fence", "split-commit",
                 \* "no-lookback", "full-page-closes"

VARIABLES source,   \* positions present in the source
          dest,     \* [position -> times written]
          ledger,   \* sequence of records, ledger[n] has sequence n
          pc,       \* worker state
          snap,     \* what a worker read and will write
          crashes

vars == <<source, dest, ledger, pc, snap, crashes>>

Pos == 1..MaxPos
None == [seq |-> 0]

Max(S) == CHOOSE x \in S : \A y \in S : y <= x
Min(S) == CHOOSE x \in S : \A y \in S : y >= x

(* A record: mark = page position; open = TRUE while its window is not done. *)
Latest == IF Len(ledger) = 0 THEN [mark |-> 0, open |-> FALSE, prev |-> 0,
                                   upper |-> 0, started |-> FALSE, seen |-> {}]
          ELSE ledger[Len(ledger)]

(* The smallest Batch positions of S. *)
RECURSIVE Page(_, _)
Page(S, n) == IF n = 0 \/ S = {} THEN {}
              ELSE LET m == Min(S) IN {m} \cup Page(S \ {m}, n - 1)

Init == /\ source = {}
        /\ dest = [p \in Pos |-> 0]
        /\ ledger = <<>>
        /\ pc = [w \in Workers |-> "idle"]
        /\ snap = [w \in Workers |-> None]
        /\ crashes = 0

Arrive(p) ==
    /\ p \notin source
    /\ IF source = {} THEN TRUE
       ELSE p > Max(source) - (IF Lookback > 0 THEN Lookback ELSE 0)
    /\ source' = source \cup {p}
    /\ UNCHANGED <<dest, ledger, pc, snap, crashes>>

(* Read the ledger and the source, decide what to write. *)
Read(w) ==
    /\ pc[w] = "idle"
    /\ LET l == Latest
           seq == Len(ledger) + 1
       IN
       IF Lookback > 0 /\ ~l.open
       THEN \* Fix the window before reading any page.
            LET h == l.mark
                newer == {p \in source : p > h}
                u == IF newer = {} THEN h ELSE Max(newer)
            IN /\ u > 0
               /\ snap' = [snap EXCEPT ![w] =
                     [seq |-> seq, rows |-> {},
                      rec |-> [mark |-> u, open |-> TRUE, prev |-> h,
                               upper |-> u, started |-> FALSE, seen |-> source]]]
       ELSE
         IF Lookback > 0
         THEN LET low == IF BUG = "no-lookback" THEN l.prev ELSE l.prev - Lookback
                  after == IF l.started THEN l.mark ELSE 0
                  todo == {p \in source : p > low /\ p > after /\ p <= l.upper}
                  page == Page(todo, Batch)
                  done == IF BUG = "full-page-closes" THEN Cardinality(page) <= Batch
                          ELSE Cardinality(page) < Batch
              IN snap' = [snap EXCEPT ![w] =
                    [seq |-> seq, rows |-> page,
                     rec |-> IF done
                             THEN [mark |-> l.upper, open |-> FALSE, prev |-> l.prev,
                                   upper |-> l.upper, started |-> TRUE, seen |-> l.seen]
                             ELSE [l EXCEPT !.mark = Max(page), !.started = TRUE]]]
         ELSE LET page == Page({p \in source : p > l.mark}, Batch)
              IN /\ page # {}
                 /\ snap' = [snap EXCEPT ![w] =
                       [seq |-> seq, rows |-> page,
                        rec |-> [mark |-> Max(page), open |-> FALSE, prev |-> 0,
                                 upper |-> 0, started |-> TRUE, seen |-> {}]]]
    /\ pc' = [pc EXCEPT ![w] = "write"]
    /\ UNCHANGED <<source, dest, ledger, crashes>>

Fenced(w) == BUG # "no-fence" /\ snap[w].seq <= Len(ledger)

(* The destination's state after writing the page: an upsert keeps one copy. *)
Written(d, rows) ==
    [p \in Pos |-> IF p \in rows THEN (IF Lookback > 0 THEN 1 ELSE d[p] + 1)
                   ELSE d[p]]

(* Without the fence a stale writer's record replaces the one it raced. *)
Record(w) == IF snap[w].seq <= Len(ledger)
             THEN [ledger EXCEPT ![snap[w].seq] = snap[w].rec]
             ELSE Append(ledger, snap[w].rec)

Finish(w) == /\ pc' = [pc EXCEPT ![w] = "idle"]
             /\ snap' = [snap EXCEPT ![w] = None]

(* Output and ledger record commit together. *)
Commit(w) ==
    /\ pc[w] = "write"
    /\ BUG \notin {"ledger-first", "split-commit"}
    /\ IF Fenced(w)
       THEN UNCHANGED <<dest, ledger>>   \* unique marker: transaction aborted
       ELSE /\ dest' = Written(dest, snap[w].rows)
            /\ ledger' = Record(w)
    /\ Finish(w)
    /\ UNCHANGED <<source, crashes>>

(* Broken design: the ledger record commits before the output. *)
CommitLedgerFirst(w) ==
    /\ BUG = "ledger-first"
    /\ \/ /\ pc[w] = "write"
          /\ IF Fenced(w)
             THEN Finish(w) /\ UNCHANGED ledger
             ELSE /\ ledger' = Record(w)
                  /\ pc' = [pc EXCEPT ![w] = "second"]
                  /\ UNCHANGED snap
          /\ UNCHANGED <<source, dest, crashes>>
       \/ /\ pc[w] = "second"
          /\ dest' = Written(dest, snap[w].rows)
          /\ Finish(w)
          /\ UNCHANGED <<source, ledger, crashes>>

(* Broken design: the output commits before the ledger record. *)
CommitSplit(w) ==
    /\ BUG = "split-commit"
    /\ \/ /\ pc[w] = "write"
          /\ dest' = Written(dest, snap[w].rows)
          /\ pc' = [pc EXCEPT ![w] = "second"]
          /\ UNCHANGED <<source, ledger, snap, crashes>>
       \/ /\ pc[w] = "second"
          /\ IF Fenced(w) THEN UNCHANGED ledger ELSE ledger' = Record(w)
          /\ Finish(w)
          /\ UNCHANGED <<source, dest, crashes>>

Crash(w) ==
    /\ pc[w] # "idle"
    /\ crashes < MaxCrashes
    /\ crashes' = crashes + 1
    /\ Finish(w)
    /\ UNCHANGED <<source, dest, ledger>>

Step(w) == Read(w) \/ Commit(w) \/ CommitLedgerFirst(w) \/ CommitSplit(w)

(* Bound the model: stop once the ledger is long. *)
Bounded == Len(ledger) <= MaxPos + 3

Next == \/ \E p \in Pos : Arrive(p)
        \/ \E w \in Workers : Step(w) \/ Crash(w)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
TypeOK == /\ source \subseteq Pos
          /\ dest \in [Pos -> Nat]

(* Appending runs never write a row twice (a lookback run upserts). *)
NoDuplicate == \A p \in Pos : dest[p] <= 1

(* A closed watermark never passes a row that is not in the destination.
   With a lookback, a row arriving behind the position of an open window is
   only promised to the next run while it is within Lookback, so the claim
   is made for runs without one. *)
NoLoss == Lookback = 0 =>
            \A p \in source : p <= Latest.mark => dest[p] >= 1

(* With a lookback: a row that was in the source when its window was fixed,
   and lies in the window, is in the destination once the window is saved.
   `seen` is a ghost field of the record: it is not stored by Hoppin. *)
WindowNoLoss ==
    (Lookback > 0 /\ Len(ledger) > 0 /\ ~Latest.open) =>
        \A p \in Latest.seen :
            (p > Latest.prev - Lookback /\ p <= Latest.upper) => dest[p] >= 1
=============================================================================
