------------------------- MODULE IndexPublication -------------------------
EXTENDS Naturals, Sequences, FiniteSets, TLC
CONSTANT Limit
W == {1,2}
Units == {"a","b"}
Codes == {"E1","E2"}
Edges == Units \X Codes
Empty == [at |-> 0, unit |-> "a", value |-> {}]
VARIABLES log, pending, reader, view, crashing, receipts
vars == <<log,pending,reader,view,crashing,receipts>>
gen == Len(log)
active == log[gen]
Init ==
    /\ log = <<{}>>
    /\ pending = [w \in W |-> Empty]
    /\ reader = 0 /\ view = {}
    /\ crashing = FALSE /\ receipts = <<>>
Stage(w,u,v) ==
    /\ ~crashing /\ pending[w] = Empty /\ gen < Limit
    /\ pending' = [pending EXCEPT ![w] = [at |-> gen, unit |-> u, value |-> v]]
    /\ UNCHANGED <<log,reader,view,crashing,receipts>>
Publish(w) ==
    LET t == pending[w]
        replacement == (active \ ({t.unit} \X Codes)) \cup ({t.unit} \X t.value)
    IN /\ ~crashing /\ t # Empty
       /\ pending' = [pending EXCEPT ![w] = Empty]
       /\ IF t.at = gen /\ replacement # active
             THEN /\ log' = Append(log, replacement)
                  /\ receipts' = Append(receipts,t)
             ELSE UNCHANGED <<log,receipts>>
       /\ UNCHANGED <<reader,view,crashing>>
Pin == /\ ~crashing /\ reader = 0 /\ reader' = gen /\ view' = active
       /\ UNCHANGED <<log,pending,crashing,receipts>>
Release == /\ reader # 0 /\ reader' = 0 /\ view' = {}
           /\ UNCHANGED <<log,pending,crashing,receipts>>
Crash == /\ ~crashing /\ crashing' = TRUE /\ reader' = 0 /\ view' = {}
         /\ pending' = [w \in W |-> Empty]
         /\ UNCHANGED <<log,receipts>>
Recover == /\ crashing /\ crashing' = FALSE /\ UNCHANGED <<log,pending,reader,view,receipts>>
Next == (\E w \in W, u \in Units, v \in SUBSET Codes: Stage(w,u,v))
        \/ (\E w \in W: Publish(w)) \/ Pin \/ Release \/ Crash \/ Recover
Snapshot == IF reader = 0 THEN view = {} ELSE reader <= gen /\ view = log[reader]
Recovery == crashing => reader = 0 /\ (\A w \in W: pending[w] = Empty)
Consistent ==
    /\ gen <= Limit /\ Len(receipts)+1 = gen
    /\ \A i \in 1..Len(receipts):
        LET t == receipts[i] IN
          /\ t.at = i
          /\ log[i+1] # log[i]
          /\ \A u \in Units, c \in Codes:
                (<<u,c>> \in log[i+1]) <=> (IF u = t.unit THEN c \in t.value ELSE <<u,c>> \in log[i])
=============================================================================
