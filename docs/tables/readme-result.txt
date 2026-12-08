On 29 November 2026, Claude Code agents on one Mac worked on a function whose new signature only the changing agent knew. At 2 sessions and again at 5, the combined build passed before repair in {langspan_passed} trials with LangSpan. Each session had its own worktree. LangSpan sent the callers notices about the changed signature. LangSpan held no writes. With a separate clone per session, the build passed in {clones_passed}, and in {tasks_passed} when agents also had their peers' task descriptions.

```mermaid
flowchart LR
    W["Separate clones"] -->|"merge late"| WF["{clones_passed} pass"]
    T["Clones with peers' tasks"] -->|"merge late"| TF["{tasks_passed} pass"]
    L["LangSpan, worktrees"] -->|"told of the changed call"| LP["{langspan_passed} pass"]
```

*Figure 1. On 29 November 2026, the study ran {trials} trials at build `0c32b413`, five per setup at each session count. Including repairs, LangSpan used {tokens_over_tasks} times the total tokens of clones with peer task descriptions and {tokens_over_clones} times those of plain clones. [Study and results](docs/evidence/k1-private-decision/README.md).*

On 30 November 2026, ten Claude Code sessions on one Mac worked on the same task in one shared checkout (build `7a7a57da`). Before repair, the combined build passed in {shared_langspan_passed} trials with LangSpan and {shared_passed} without it. LangSpan used {shared_tokens} times the tokens per accepted task, including repairs. [Ten-session study and results](docs/evidence/k1-shared-checkout-n10/README.md).
