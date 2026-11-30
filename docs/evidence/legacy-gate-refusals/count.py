"""Count the test refusals per day in rows.tsv. Usage: python3 -I -B count.py rows.tsv"""
import collections
import sys

counts = collections.Counter()
with open(sys.argv[1], encoding="utf-8") as f:
    next(f)
    for line in f:
        day, outcome = line.rstrip("\n").split("\t")
        if outcome.startswith("refused_tests:"):
            counts[day] += 1
for day in sorted(counts):
    print(day, counts[day])
print("total", sum(counts.values()))
