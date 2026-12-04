------------------------ MODULE ConcurrentLandingPromotion ------------------------
EXTENDS Sequences, FiniteSets, Naturals

CONSTANTS Tickets, RequireSquashAncestor, UseSquashFallback
VARIABLES stage, queue, head, history, base, candidate, checked,
          mainMoved, promotion, squash, synced
vars == <<stage, queue, head, history, base, candidate, checked,
          mainMoved, promotion, squash, synced>>
git == <<head, history>>
attempt == <<base, candidate, checked>>
release == <<mainMoved, promotion, squash, synced>>

Commit(id, tree) == [id |-> id, tree |-> tree]
Root == Commit("root", {})
None == Commit("none", {})
Main1 == Commit("m1", {"m1"})
Main2 == Commit("m2", {"m1", "m2"})
Main == IF mainMoved THEN Main2 ELSE Main1
Holders == {i \in Tickets : stage[i] \in {"held", "built", "passed", "pushed"}}

Init ==
    /\ stage = [i \in Tickets |-> "ready"] /\ queue = <<>>
    /\ head = Root /\ history = {Root}
    /\ base = None /\ candidate = None /\ checked = None
    /\ mainMoved = FALSE /\ promotion = None /\ squash = None /\ synced = FALSE

Join(i) ==
    /\ stage[i] = "ready" /\ (Holders # {} \/ queue # <<>>)
    /\ stage' = [stage EXCEPT ![i] = "waiting"] /\ queue' = Append(queue, i)
    /\ UNCHANGED <<git, attempt, release>>

Grant(i) ==
    /\ Holders = {}
    /\ IF queue = <<>> THEN stage[i] = "ready" ELSE i = Head(queue)
    /\ stage' = [stage EXCEPT ![i] = "held"]
    /\ queue' = IF queue = <<>> THEN queue ELSE Tail(queue)
    /\ UNCHANGED <<git, attempt, release>>

Build(i) ==
    /\ stage[i] = "held"
    /\ base' = head /\ candidate' = Commit(i, head.tree \cup {i})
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
       THEN /\ head' = candidate /\ history' = history \cup {candidate}
            /\ stage' = [stage EXCEPT ![i] = "pushed"]
       ELSE /\ UNCHANGED git /\ stage' = [stage EXCEPT ![i] = "held"]
    /\ UNCHANGED <<queue, attempt, release>>

ReleaseTurn(i) ==
    /\ stage[i] = "pushed" /\ stage' = [stage EXCEPT ![i] = "done"]
    /\ UNCHANGED <<queue, git, attempt, release>>

MoveMain ==
    /\ ~mainMoved /\ squash = None /\ mainMoved' = TRUE
    /\ UNCHANGED <<stage, queue, git, attempt, promotion, squash, synced>>

OpenPromotion ==
    /\ head # Root /\ promotion = None
    /\ promotion' \in {head, Commit("rebuilt", head.tree),
                       Commit("mergedMain", head.tree \cup Main.tree)}
    /\ UNCHANGED <<stage, queue, git, attempt, mainMoved, squash, synced>>

SquashMerge ==
    /\ promotion # None /\ squash = None
    /\ squash' = Commit("squash", Main.tree \cup promotion.tree)
    /\ UNCHANGED <<stage, queue, git, attempt, mainMoved, promotion, synced>>

SyncTrunk ==
    /\ squash # None /\ ~synced /\ synced' = TRUE
    /\ head' = Commit("sync", head.tree \cup squash.tree)
    /\ history' = history \cup {head', squash, Main, Main1}
    /\ UNCHANGED <<stage, queue, attempt, mainMoved, promotion, squash>>

MatchingTrees == {c \in history : c.tree = promotion.tree}
Placed ==
    IF squash = None THEN None
    ELSE IF promotion \in history THEN promotion
    ELSE IF MatchingTrees # {} THEN CHOOSE c \in MatchingTrees : TRUE
    ELSE IF UseSquashFallback /\ (~RequireSquashAncestor \/ squash \in history) THEN promotion
    ELSE None

Serve(i) == Grant(i) \/ Build(i) \/ Gate(i) \/ Push(i) \/ ReleaseTurn(i)
Next ==
    \/ \E i \in Tickets : Join(i) \/ Serve(i)
    \/ MoveMain \/ OpenPromotion \/ SquashMerge \/ SyncTrunk
    \/ /\ \A i \in Tickets : stage[i] = "done"
       /\ UNCHANGED vars

Spec == Init /\ [][Next]_vars /\ (\A i \in Tickets : WF_vars(Serve(i)))

C9_OneTurn == Cardinality(Holders) <= 1
C13_Fifo == [][\A i \in Holders' \ Holders : queue = <<>> \/ i = Head(queue)]_vars
L1_ExactTree == [][\A i \in Tickets :
    (stage[i] # "pushed" /\ stage'[i] = "pushed") => head'.tree = checked.tree]_vars
L2_PlacedWorkInHistory == Placed # None => \E c \in history : promotion.tree \subseteq c.tree
L3_SyncedSquashPlaced ==
    (squash \in history /\ promotion \notin history /\ MatchingTrees = {}) => Placed = promotion
L4_WaiterGetsTurn == \A i \in Tickets : (stage[i] = "waiting") ~> (i \in Holders)
================================================================================
