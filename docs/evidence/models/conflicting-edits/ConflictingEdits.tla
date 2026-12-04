-------------------------- MODULE ConflictingEdits --------------------------
EXTENDS Naturals
CONSTANT RequireNotice
VARIABLES pending, remaining, notice, told, ended

vars == <<pending, remaining, notice, told, ended>>
Sessions == {1, 2}
Files == {1, 2}
Calls == Sessions \X {1, 2}
Paths(call) == IF call[2] = 1 THEN {call[1]} ELSE Files
Listed == {2}

Init ==
    /\ pending = [s \in Sessions |-> 1]
    /\ remaining = [c \in Calls |-> 0]
    /\ notice = FALSE /\ told = FALSE /\ ended = {}

HasRequest(s) == s \notin ended /\ pending[s] <= 2
Request(s) == <<s, pending[s]>>
Blocked(s) ==
    /\ HasRequest(s)
    /\ \E c \in Calls : c[1] # s /\ remaining[c] > 0 /\ Paths(c) \cap Paths(Request(s)) # {}

NeedsNotice(s) == notice /\ s = 2 /\ ~told /\ Paths(Request(s)) \cap Listed # {}

Attempt(s) ==
    /\ HasRequest(s) /\ ~Blocked(s)
    /\ IF RequireNotice /\ NeedsNotice(s)
       THEN /\ told' = TRUE
            /\ UNCHANGED <<pending, remaining>>
       ELSE /\ pending' = [pending EXCEPT ![s] = @ + 1]
            /\ remaining' = [remaining EXCEPT ![Request(s)] = 2]
            /\ UNCHANGED told
    /\ UNCHANGED <<notice, ended>>

Publish ==
    /\ ~notice /\ 1 \notin ended
    /\ notice' = TRUE
    /\ UNCHANGED <<pending, remaining, told, ended>>

Brief ==
    /\ notice /\ ~told /\ 2 \notin ended
    /\ told' = TRUE
    /\ UNCHANGED <<pending, remaining, notice, ended>>

Release(c) ==
    /\ remaining[c] > 0 /\ c[1] \notin ended
    /\ remaining' = [remaining EXCEPT ![c] = 0]
    /\ UNCHANGED <<pending, notice, told, ended>>

Stop(s) ==
    /\ s \notin ended /\ \E c \in Calls : c[1] = s /\ remaining[c] > 0
    /\ remaining' = [c \in Calls |-> IF c[1] = s THEN 0 ELSE remaining[c]]
    /\ UNCHANGED <<pending, notice, told, ended>>

End(s) ==
    /\ s \notin ended
    /\ ended' = ended \cup {s}
    /\ UNCHANGED <<pending, remaining, notice, told>>

Tick ==
    /\ \E c \in Calls : remaining[c] > 0
    /\ remaining' = [c \in Calls |-> IF remaining[c] > 0 THEN remaining[c] - 1 ELSE 0]
    /\ UNCHANGED <<pending, notice, told, ended>>

Idle == ended = Sessions /\ (\A c \in Calls : remaining[c] = 0) /\ UNCHANGED vars

Next ==
    \/ \E s \in Sessions : Attempt(s) \/ Stop(s) \/ End(s)
    \/ \E c \in Calls : Release(c)
    \/ Publish \/ Brief \/ Tick \/ Idle

ClockMayStop == Init /\ [][Next]_vars
Spec == ClockMayStop /\ WF_vars(Tick)

C4_AdmissionRespectsHolders ==
    [][\A c, h \in Calls :
        (remaining[c] = 0 /\ remaining'[c] > 0 /\ c[1] # h[1] /\ remaining[h] > 0)
        => Paths(c) \cap Paths(h) = {}]_vars
C14_ToldBeforeAdmission ==
    [][\A c \in Calls :
        (remaining[c] = 0 /\ remaining'[c] > 0 /\ c[1] = 2 /\ notice /\ Paths(c) \cap Listed # {})
        => told]_vars
C6_EveryHoldEnds == \A c \in Calls : (remaining[c] > 0) ~> (remaining[c] = 0)
C6_NoPermanentCycle == (Blocked(1) /\ Blocked(2)) ~> ~(Blocked(1) /\ Blocked(2))
=============================================================================
