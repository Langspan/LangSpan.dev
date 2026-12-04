--------------------------- MODULE StaleAgentRecovery ---------------------------
EXTENDS FiniteSets, Naturals

CONSTANT RequireUnclaimed
Callers == {"bob", "carol"}
VARIABLES process, observed, endedCallers, credits, lease, replay, lastAdopt
vars == <<process, observed, endedCallers, credits, lease, replay, lastAdopt>>

Init ==
    /\ process = "running" /\ observed = "alive"
    /\ endedCallers = {} /\ credits = {}
    /\ lease = "active" /\ replay = "none"
    /\ lastAdopt = [ended |-> FALSE, reply |-> "none"]

StopAnswering ==
    /\ process = "running" /\ process' = "silent"
    /\ UNCHANGED <<observed, endedCallers, credits, lease, replay, lastAdopt>>

Exit ==
    /\ process = "silent" /\ process' = "exited"
    /\ UNCHANGED <<observed, endedCallers, credits, lease, replay, lastAdopt>>

Sweep ==
    /\ process \in {"silent", "exited"}
    /\ observed' = IF process = "exited" THEN "exited" ELSE "unknown"
    /\ UNCHANGED <<process, endedCallers, credits, lease, replay, lastAdopt>>

Expire ==
    /\ lease = "active" /\ lease' = "expired"
    /\ UNCHANGED <<process, observed, endedCallers, credits, replay, lastAdopt>>

Resume ==
    /\ process = "exited" /\ process' = "resumed" /\ observed' = "alive"
    /\ lease' = IF lease = "active" THEN "invalidated" ELSE lease
    /\ UNCHANGED <<endedCallers, credits, replay, lastAdopt>>

ReplayOldGrant ==
    /\ process = "resumed" /\ replay' = IF lease = "active" THEN "valid" ELSE "lost"
    /\ UNCHANGED <<process, observed, endedCallers, credits, lease, lastAdopt>>

EndBob ==
    /\ endedCallers = {} /\ endedCallers' = {"bob"}
    /\ UNCHANGED <<process, observed, credits, lease, replay, lastAdopt>>

Reply(caller) ==
    IF caller \in endedCallers THEN "session_ended"
    ELSE IF observed # "exited" THEN "session_live"
    ELSE IF caller \in credits THEN "replayed"
    ELSE IF RequireUnclaimed /\ credits # {} THEN "already_adopted"
    ELSE "adopted"

Adopt(caller) ==
    /\ lastAdopt' = [ended |-> caller \in endedCallers, reply |-> Reply(caller)]
    /\ credits' = IF Reply(caller) = "adopted" THEN credits \cup {caller} ELSE credits
    /\ UNCHANGED <<process, observed, endedCallers, lease, replay>>

Next == StopAnswering \/ Exit \/ Sweep \/ Expire \/ Resume \/ ReplayOldGrant
        \/ EndBob \/ (\E caller \in Callers : Adopt(caller))

Spec == Init /\ [][Next]_vars /\ WF_vars(Sweep)

R1_OneAdopter == Cardinality(credits) <= 1
R2_ResumedLease == replay # "valid" /\ (process = "resumed" => lease # "active")
R3_EndedCaller == lastAdopt.ended => lastAdopt.reply = "session_ended"
R4_ExitDiscovered ==
    (process = "exited" /\ credits = {}) ~>
    ((\E c \in Callers : Reply(c) = "adopted") \/ credits # {} \/ process = "resumed")

R3_NoRecoveryWitness ==
    ~(credits = {"carol"} /\ lastAdopt.reply = "session_ended" /\ replay = "lost")
================================================================================
