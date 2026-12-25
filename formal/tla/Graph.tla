------------------------------- MODULE Graph -------------------------------
(* The graph executor (crates/hoppin-engine/src/graph.rs): one thread per
   step, batches over bounded queues, outputs committed after every step has
   finished.

   The graph is the shape most likely to block: one input feeds both sides of
   a join, one side through a filter, and also a second output.

        in ----------------> join ---> out1
        | \-> filter ------> join (second input)
        \------------------> out2

   Every step has one queue for all of its inputs. A step that fails closes
   its queue, which ends a blocked send. The run can be cancelled at any
   time. *)
EXTENDS Integers, Sequences, FiniteSets

CONSTANTS Batches, Capacity, MaxFailures,
          BUG  \* "none", "keeps-queue-open", "commit-each", "two-queues"

Steps == {"in", "filter", "join", "out1", "out2"}
Outputs == {"out1", "out2"}
Next_of(s) == CASE s = "in" -> <<"join", "filter", "out2">>
                [] s = "filter" -> <<"join2">>
                [] s = "join" -> <<"out1">>
                [] OTHER -> <<>>
(* "join2" is the join's second input. With "two-queues" it has its own. *)
Queue(t) == IF t = "join2" /\ BUG # "two-queues" THEN "join" ELSE t
Queues == {"filter", "join", "join2", "out1", "out2"}
Into(s) == CASE s = "join" -> 2 [] s = "in" -> 0 [] OTHER -> 1

VARIABLES queue,    \* queue contents: "row", "end" (first side), "end2"
          closed,   \* queues whose step is gone
          state,    \* "run", "done", "failed", "gone"
          todo,     \* messages a step still has to send, in order
          read,     \* batches the input has read
          open,     \* inputs of a step that have not ended
          committed, cancelled, failures

vars == <<queue, closed, state, todo, read, open, committed, cancelled, failures>>

Init == /\ queue = [q \in Queues |-> <<>>]
        /\ closed = {}
        /\ state = [s \in Steps |-> "run"]
        /\ todo = [s \in Steps |-> <<>>]
        /\ read = 0
        /\ open = [s \in Steps |-> Into(s)]
        /\ committed = {}
        /\ cancelled = FALSE
        /\ failures = 0

(* One message for each next step. *)
ForAll(s, m) ==
    [i \in 1..Len(Next_of(s)) |->
        LET t == Next_of(s)[i]
        IN [to |-> Queue(t), msg |-> IF m = "end" /\ t = "join2" THEN "end2" ELSE m]]

Own(s) == IF s = "join" /\ BUG = "two-queues" THEN {"join", "join2"}
          ELSE IF s = "in" THEN {} ELSE {s}

Stop(s, how) ==
    /\ state' = [state EXCEPT ![s] = how]
    /\ IF BUG = "keeps-queue-open" /\ how = "failed"
       THEN UNCHANGED closed
       ELSE closed' = closed \cup Own(s)

Send(s) ==
    /\ state[s] = "run" /\ todo[s] # <<>>
    /\ LET m == Head(todo[s]) IN
       IF m.to \in closed
       THEN /\ Stop(s, "gone")
            /\ UNCHANGED <<queue, todo, committed>>
       ELSE /\ Len(queue[m.to]) < Capacity
            /\ queue' = [queue EXCEPT ![m.to] = Append(@, m.msg)]
            /\ todo' = [todo EXCEPT ![s] = Tail(@)]
            /\ UNCHANGED <<state, closed, committed>>
    /\ UNCHANGED <<read, open, cancelled, failures>>

ReadInput ==
    /\ state["in"] = "run" /\ todo["in"] = <<>>
    /\ IF cancelled
       THEN Stop("in", "failed") /\ UNCHANGED <<todo, read>>
       ELSE /\ IF read < Batches
               THEN /\ todo' = [todo EXCEPT !["in"] = ForAll("in", "row")]
                    /\ read' = read + 1
                    /\ UNCHANGED <<state, closed>>
               ELSE IF read = Batches
                    THEN /\ todo' = [todo EXCEPT !["in"] = ForAll("in", "end")]
                         /\ read' = read + 1
                         /\ UNCHANGED <<state, closed>>
                    ELSE Stop("in", "done") /\ UNCHANGED <<todo, read>>
    /\ UNCHANGED <<queue, open, committed, cancelled, failures>>

(* The queue a step reads now. With two queues the join reads all of its
   second input before the first. *)
From(s) == IF s = "join" /\ BUG = "two-queues"
           THEN (IF open[s] = 2 THEN "join2" ELSE "join")
           ELSE s

Receive(s) ==
    /\ s # "in" /\ state[s] = "run" /\ todo[s] = <<>> /\ open[s] > 0
    /\ LET q == From(s) IN
       /\ queue[q] # <<>>
       /\ queue' = [queue EXCEPT ![q] = Tail(@)]
       /\ IF Head(queue[q]) = "row"
          THEN /\ todo' = [todo EXCEPT ![s] = ForAll(s, "row")]
               /\ UNCHANGED open
          ELSE /\ open' = [open EXCEPT ![s] = @ - 1]
               /\ todo' = [todo EXCEPT ![s] =
                             IF open[s] = 1 THEN ForAll(s, "end") ELSE <<>>]
    /\ UNCHANGED <<closed, state, read, committed, cancelled, failures>>

(* Every sender stopped without ending: the receive fails. *)
Senders(s) == {p \in Steps : \E i \in 1..Len(Next_of(p)) : Queue(Next_of(p)[i]) \in Own(s)}

Orphaned(s) ==
    /\ s # "in" /\ state[s] = "run" /\ todo[s] = <<>> /\ open[s] > 0
    /\ queue[From(s)] = <<>>
    /\ \A p \in Senders(s) : state[p] # "run"
    /\ Stop(s, "gone")
    /\ UNCHANGED <<queue, todo, read, open, committed, cancelled, failures>>

Finish(s) ==
    /\ s # "in" /\ state[s] = "run" /\ todo[s] = <<>> /\ open[s] = 0
    /\ Stop(s, "done")
    /\ IF BUG = "commit-each" /\ s \in Outputs
       THEN committed' = committed \cup {s} ELSE UNCHANGED committed
    /\ UNCHANGED <<queue, todo, read, open, cancelled, failures>>

Fault(s) ==
    /\ state[s] = "run" /\ failures < MaxFailures
    /\ failures' = failures + 1
    /\ Stop(s, "failed")
    /\ UNCHANGED <<queue, todo, read, open, committed, cancelled>>

Cancel == /\ ~cancelled /\ \E s \in Steps : state[s] = "run"
          /\ cancelled' = TRUE
          /\ UNCHANGED <<queue, closed, state, todo, read, open, committed, failures>>

(* After joining every thread: commit only if all of them finished and no
   cancel came. *)
Commit ==
    /\ BUG # "commit-each" /\ committed = {}
    /\ \A s \in Steps : state[s] = "done"
    /\ ~cancelled
    /\ committed' = Outputs
    /\ UNCHANGED <<queue, closed, state, todo, read, open, cancelled, failures>>

Over == /\ \A s \in Steps : state[s] # "run"
        /\ UNCHANGED vars

Progress == \/ ReadInput \/ Commit
            \/ \E s \in Steps : Send(s) \/ Receive(s) \/ Orphaned(s) \/ Finish(s)

Next == Progress \/ Cancel \/ Over \/ \E s \in Steps : Fault(s)

Spec == Init /\ [][Next]_vars /\ WF_vars(Progress)

-----------------------------------------------------------------------------
(* Nothing is written unless every step succeeded. A cancel that arrives
   after the last check does not undo a commit. *)
AllOrNothing ==
    committed # {} => \A s \in Steps : state[s] = "done"

EveryStepStops == <>(\A s \in Steps : state[s] # "run")
=============================================================================
