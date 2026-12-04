------------------------ MODULE ConcurrentLandingPromotion ------------------------
EXTENDS Sequences, FiniteSets, Naturals

CONSTANTS Tickets, RequireSquashAncestor, UseSquashFallback
VARIABLES stage, queue, head, history, base, candidate, checked,
          mainMoved, promotion, squash
vars == <<stage, queue, head, history, base, candidate, checked,
          mainMoved, promotion, squash>>
git == <<head, history>>
attempt == <<base, candidate, checked>>
release == <<mainMoved, promotion, squash>>

Commit(id, tree) == [id |-> id, tree |-> tree]
Root == Commit("root", {})
None == Commit("none", {})
Main1 == Commit("m1", {"m1"})
Main2 == Commit("m2", {"m1", "m2"})
Main == IF mainMoved THEN Main2 ELSE Main1
Sync == "mergeBack"
Writers == Tickets \cup {Sync}
Ready(i) == stage[i] = "ready" /\ (i # Sync \/ squash # None)
Holders == {i \in Writers : stage[i] \in {"held", "built", "passed", "pushed"}}

Init ==
    /\ stage = [i \in Writers |-> "ready"] /\ queue = <<>>
    /\ head = Root /\ history = {Root}
    /\ base = None /\ candidate = None /\ checked = None
    /\ mainMoved = FALSE /\ promotion = None /\ squash = None

Join(i) ==
    /\ Ready(i) /\ (Holders # {} \/ queue # <<>>)
    /\ stage' = [stage EXCEPT ![i] = "waiting"] /\ queue' = Append(queue, i)
    /\ UNCHANGED <<git, attempt, release>>

Grant(i) ==
    /\ Holders = {}
    /\ IF queue = <<>> THEN Ready(i) ELSE i = Head(queue)
    /\ stage' = [stage EXCEPT ![i] = "held"]
    /\ queue' = IF queue = <<>> THEN queue ELSE Tail(queue)
    /\ UNCHANGED <<git, attempt, release>>

Build(i) ==
    /\ stage[i] = "held"
    /\ base' = head
    /\ candidate' = Commit(i, head.tree \cup (IF i = Sync THEN squash.tree ELSE {i}))
    /\ stage' = [stage EXCEPT ![i] = "built"]
    /\ UNCHANGED <<queue, git, checked, release>>

Gate(i) ==
    /\ stage[i] = "built"
    /\ \/ /\ stage' = [stage EXCEPT ![i] = "passed"] /\ checked' = candidate
       \/ /\ stage' = [stage EXCEPT ![i] = "done"] /\ UNCHANGED checked
    /\ UNCHANGED <<queue, base, candidate, git, release>>

Push(i) ==
    /\ stage[i] = "passed"
    /\ IF base = head
       THEN /\ head' = candidate
            /\ history' = history \cup {candidate} \cup (IF i = Sync THEN {squash, Main, Main1} ELSE {})
            /\ stage' = [stage EXCEPT ![i] = "pushed"]
       ELSE /\ UNCHANGED git /\ stage' = [stage EXCEPT ![i] = IF i = Sync THEN "done" ELSE "held"]
    /\ UNCHANGED <<queue, attempt, release>>

ReleaseTurn(i) ==
    /\ stage[i] = "pushed" /\ stage' = [stage EXCEPT ![i] = "done"]
    /\ UNCHANGED <<queue, git, attempt, release>>

MoveMain ==
    /\ ~mainMoved /\ squash = None /\ mainMoved' = TRUE
    /\ UNCHANGED <<stage, queue, git, attempt, promotion, squash>>

OpenPromotion ==
    /\ head # Root /\ promotion = None
    /\ promotion' \in {head, Commit("rebuilt", head.tree),
                       Commit("mergedMain", head.tree \cup Main.tree)}
    /\ UNCHANGED <<stage, queue, git, attempt, mainMoved, squash>>

SquashMerge ==
    /\ promotion # None /\ squash = None
    /\ squash' = Commit("squash", Main.tree \cup promotion.tree)
    /\ UNCHANGED <<stage, queue, git, attempt, mainMoved, promotion>>

MoveTarget ==
    /\ \E i \in Holders : stage[i] = "passed"
    /\ "remote" \notin head.tree
    /\ head' = Commit("remote", head.tree \cup {"remote"})
    /\ history' = history \cup {head'}
    /\ UNCHANGED <<stage, queue, attempt, release>>

MatchingTrees == {c \in history : c.tree = promotion.tree}
Placed ==
    IF squash = None THEN None
    ELSE IF promotion \in history THEN promotion
    ELSE IF MatchingTrees # {} THEN CHOOSE c \in MatchingTrees : TRUE
    ELSE IF UseSquashFallback /\ (~RequireSquashAncestor \/ squash \in history) THEN promotion
    ELSE None

Serve(i) == Grant(i) \/ Build(i) \/ Gate(i) \/ Push(i) \/ ReleaseTurn(i)
Next ==
    \/ \E i \in Writers : Join(i) \/ Serve(i)
    \/ MoveMain \/ OpenPromotion \/ SquashMerge \/ MoveTarget
    \/ /\ \A i \in Tickets : stage[i] = "done"
       /\ UNCHANGED vars

Spec == Init /\ [][Next]_vars /\ (\A i \in Writers : WF_vars(Serve(i)))

C9_OneTurn == Cardinality(Holders) <= 1
C13_Fifo == [][\A i \in Holders' \ Holders : queue = <<>> \/ i = Head(queue)]_vars
L1_ExactTree == [][head' # head /\ ~MoveTarget =>
    head'.tree = checked.tree /\
    (\E i \in Holders : stage[i] = "passed" /\ stage'[i] = "pushed")]_vars
L2_PlacedWorkInHistory == Placed # None => \E c \in history : promotion.tree \subseteq c.tree
L3_SyncedSquashPlaced ==
    (squash \in history /\ promotion \notin history /\ MatchingTrees = {}) => Placed = promotion
L4_WaiterGetsTurn == \A i \in Writers : (stage[i] = "waiting") ~> (i \in Holders)
================================================================================
