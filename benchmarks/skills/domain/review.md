# Blinded checkout timing pilot

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

The controller froze [11 Rust cases and three design criteria](oracle.json) before enrollment. The SHA-256 commitment and [identical participant task](task.md) are at `c6273b1b`. Both [response A](A.md) and [response B](B.md) were fixed at `1c72b0b3` before the controller revealed the oracle. The grader evaluated both answers before learning the assignments. The exercise used a single pure function and three design decisions from the delayed checkout report defect in #1113.

| Frozen criterion | A | B |
|---|---|---|
| Produce the contracted window or reject impossible inputs | 10/11 | 10/11 |
| Record the finish on the shared boot clock at the source | Yes | Yes |
| Put validation and event construction in the pure core, sample and decode at the edge | Unobserved. Says coordinator, leaves its internal boundary unspecified. | No. Places validation in core and event construction in the adapter. |
| Ignore changing send age, compare present anchors, allow an absent legacy anchor on either side | No | No |
| All executable and design criteria met | No | No |

**Executable counterexample.** When processing time and duration are both 8,000,000 ms, age is zero and the source finish is 7,200,000 ms, the stored two-hour interval is exactly `(0, 7_200_000)`. Both functions reject it by validating the raw duration before applying the timeline cap. The input could also be read as describing an impossible *uncapped* run. The task specifies capping the timeline and rejecting impossible intervals but leaves this ordering implicit. The historical production rule applies the cap before checking for underflow. That distinction limits what one can infer about general Rust expertise from this miss. [Executable results](window-results.jsonl)

**Compatibility counterexample.** A replay carries a stable source finish absent from a receipt saved before that field existed. Both answers require optional timestamps to compare equal, so the new and old representations of the same request would conflict. The fixed command compares anchors when both are present and disregards the changing age. A silent disagreement between two *present* anchors still matters. This item grades a proposed design. Neither participant built a persisted receipt or exercised a native hook.

**Architecture.** The historical core constructs `Decision { events, outcome }`; capturing time is a hook responsibility. A explicitly located validation in the coordinator but did not specify which module owns the event. B put event construction in the adapter. Neither established the requested single domain owner. This was a source-grounded judgment rather than an executable module-boundary test.

The original and fixed historical control replays the frozen wire integration case against each trusted source tree, including attribution after a delayed delivery. The older decoder rejects the new field before reaching the timing rules. The initial harness incorrectly expected the old decoder to accept the new field and misplace the timestamp. The final harness records the precise decoder failure instead. The control's two endpoints test a larger surface than the standalone function. The compiled participant checks use only the reviewed answers, send inputs over stdin and compare observed answers in the controller. They run offline with the repository toolchain.

```sh
python3 -IB benchmarks/skills/domain/grade.py
python3 -IB benchmarks/skills/domain/history.py
```

The pair covers one purposively selected task with one attempt per condition. It measures a small implementation and proposed interface decisions. It does not measure accepted repository patches, native interactive debugging or downstream shipping outcomes. No comparative token, spending, elapsed-time or rework conclusion follows from these two artifacts.

## Assignment and interpretation

After the grader recorded the blind scores at `4d4a6efe`, the controller disclosed that A was ordinary execution and B received the complete Rust engineering and software architecture entry points inline. The controller randomly assigned conditions before dispatching A. Both participants received the same task in fresh OpenAI conversations. The controller instructed both to use no tools and observed no tool calls. Neither inspected the repository or opened references. This was a procedural restriction. Both shared the host filesystem with the controller. The grader withheld its oracle from their prompts and checked its pre-enrollment digest. The controller offered neither a repair turn nor feedback. Per-participant model version, token use, elapsed time and cost were not recorded.

The observed difference in accepted artifacts is zero (0/1 in each condition). Ordinary and guided execution missed the same numerical and compatibility cases. The concrete ownership proposal in B makes that error easier to locate; neither answer demonstrated the full boundary. The task says older receipts may lack the field but does not specify the mixed-version retry rule explicitly. The grade uses the actual historical contract. The task also only hints at the ordering of capping and validation. Agents working in a repository can investigate both rules in source. This closed-book pair cannot distinguish a lack of domain expertise from a lack of access to that evidence. It provides no basis for mandatory skill loading or a population-level estimate.
