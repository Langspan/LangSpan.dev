--------------------------- MODULE LeaseOwnership ---------------------------
EXTENDS Naturals
CONSTANT RequireFreeFile
VARIABLES now, generation, lease, observed, replay

vars == <<now, generation, lease, observed, replay>>
Sessions == {1, 2}
Ids == {1, 2}
Horizon == 3
Terminal == {"completed", "expired", "invalidated"}
Empty == [owner |-> 0, born |-> 0, deadline |-> 0, status |-> "unused", ends |-> 0]
EndLease(record, reason) == [record EXCEPT !.status = reason, !.ends = @ + 1]

Init ==
    /\ now = 0 /\ generation = 1
    /\ lease = [i \in Ids |-> Empty]
    /\ observed = {}
    /\ replay = [born |-> 0, answeredIn |-> 0, valid |-> FALSE]

Current(i) ==
    /\ lease[i].status = "active"
    /\ lease[i].born = generation
    /\ now < lease[i].deadline

Grant(s, i) ==
    /\ lease[i].status = "unused"
    /\ now + 2 <= Horizon
    /\ RequireFreeFile => (\A j \in Ids : ~Current(j))
    /\ lease' = [lease EXCEPT ![i] = [owner |-> s, born |-> generation,
                                       deadline |-> now + 2, status |-> "active", ends |-> 0]]
    /\ UNCHANGED <<now, generation, observed, replay>>

Complete(s, i) ==
    /\ Current(i) /\ lease[i].owner = s
    /\ lease' = [lease EXCEPT ![i] = EndLease(@, "completed")]
    /\ UNCHANGED <<now, generation, observed, replay>>

Replay(i) ==
    /\ lease[i].status # "unused"
    /\ replay' = [born |-> lease[i].born, answeredIn |-> generation, valid |-> Current(i)]
    /\ UNCHANGED <<now, generation, lease, observed>>

Tick ==
    /\ now < Horizon
    /\ now' = now + 1
    /\ lease' = [i \in Ids |->
          IF lease[i].status = "active" /\ lease[i].deadline <= now'
          THEN EndLease(lease[i], "expired") ELSE lease[i]]
    /\ UNCHANGED <<generation, observed, replay>>

Restart ==
    /\ generation = 1
    /\ generation' = generation + 1 /\ now' = 0
    /\ lease' = [i \in Ids |-> IF lease[i].status = "active"
          THEN EndLease(lease[i], "invalidated") ELSE lease[i]]
    /\ observed' = {}
    /\ UNCHANGED replay

Observe(s) ==
    /\ observed' = IF s \in observed THEN observed \ {s} ELSE observed \cup {s}
    /\ UNCHANGED <<now, generation, lease, replay>>

Next ==
    \/ \E s \in Sessions, i \in Ids : Grant(s, i) \/ Complete(s, i)
    \/ \E i \in Ids : Replay(i)
    \/ \E s \in Sessions : Observe(s)
    \/ Tick \/ Restart

Spec == Init /\ [][Next]_vars /\ WF_vars(Tick)

C4_Exclusive == \A i, j \in Ids : (Current(i) /\ Current(j)) => i = j
C5_CurrentGeneration == \A i \in Ids : lease[i].status = "active" => lease[i].born = generation
C5_EndCount == \A i \in Ids : lease[i].ends = (IF lease[i].status \in Terminal THEN 1 ELSE 0)
C5_EndsOnce ==
    [][\A i \in Ids :
        /\ lease[i].status \in Terminal => lease'[i] = lease[i]
        /\ lease[i].status = "active" => lease'[i].status \in Terminal \cup {"active"}]_vars
C6_LivenessPreservesLease ==
    [][(observed' # observed /\ generation' = generation) => UNCHANGED lease]_vars
C6_HeldWriteEnds == \A i \in Ids : (lease[i].status = "active") ~> (lease[i].status \in Terminal)
S9_ReplayFenced == replay.valid => replay.born = replay.answeredIn
=============================================================================
