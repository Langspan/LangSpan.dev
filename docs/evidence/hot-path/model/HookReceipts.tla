---- MODULE HookReceipts ----
EXTENDS Naturals

CONSTANTS EarlyAck, WaitForBoth, Pipeline
VARIABLES received, pending, durable, acked, crashed
vars == <<received, pending, durable, acked, crashed>>
Ids == {1, 2}

Init == /\ received = {} /\ pending = {} /\ durable = {} /\ acked = {} /\ crashed = FALSE

Receive(id) ==
    /\ id \notin received
    /\ id = 1 \/ 1 \in acked \/ Pipeline
    /\ received' = received \cup {id}
    /\ pending' = pending \cup {id}
    /\ UNCHANGED <<durable, acked, crashed>>

Flush ==
    /\ pending # {}
    /\ ~WaitForBoth \/ received = Ids
    /\ durable' = durable \cup pending
    /\ pending' = {}
    /\ UNCHANGED <<received, acked, crashed>>

Reply(id) ==
    /\ id \in received \ acked
    /\ id \in durable \/ (EarlyAck /\ id \in pending)
    /\ acked' = acked \cup {id}
    /\ UNCHANGED <<received, pending, durable, crashed>>

Crash ==
    /\ ~crashed
    /\ crashed' = TRUE
    /\ received' = durable
    /\ pending' = {}
    /\ UNCHANGED <<durable, acked>>

Next == (\E id \in Ids : Receive(id) \/ Reply(id)) \/ Flush \/ Crash
Spec == /\ Init /\ [][Next]_vars
        /\ WF_vars(Flush)
        /\ \A id \in Ids : WF_vars(Receive(id)) /\ WF_vars(Reply(id))

\* Reachability experiment. Only an interrupted unflushed request may crash.
Interrupted == Init /\ [][(\E id \in Ids : Receive(id) \/ Reply(id)) \/ Flush
                           \/ (Crash /\ pending # {} /\ durable = {})]_vars

DurableAck == acked \subseteq durable
Finishes == <>(acked = Ids)
NeverFinishedAfterCrash == ~(crashed /\ acked = Ids)
NeverLostAnAcknowledgedWrite == ~(crashed /\ ~(acked \subseteq durable))
====
