# When more workers cost more per accepted change

Four accepted tasks in one hour on one worker give four tasks per elapsed hour. In an illustrative four-worker comparison, the same four tasks take half an hour at twice the total compute. Elapsed speedup is 2×. Parallel efficiency is 2/4. Compute per accepted task doubles. Include failed attempts and idle time, then check whether the waiting buyer values the half-hour saving. Compare queue and human review capacity before adding another worker.

For a dependency graph, suppose reproduction takes 3 minutes, independent repairs A and B take 4 and 9, and a combined gate takes 2. Earliest finish with two workers is 3 + max(4, 9) + 2 = 14 minutes. A third worker cannot shorten that critical path. If B is waiting for a single owner to select checkout behavior, record the decision wait. Two bounded prototypes can inform the owner while one person keeps the decision coherent. Recompute the graph after the shared blocker resolves.
