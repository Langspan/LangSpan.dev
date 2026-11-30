In a benchmark where only the change itself shows its new form, the combined build passed before repair in {langspan_passed} trials with LangSpan, at 2 sessions and again at 5. Each LangSpan session worked in its own worktree of one repository, and LangSpan told it when another session changed how a function is called. That notice made the difference; LangSpan held or refused no write. With each session in a separate clone, the build passed in {clones_passed}, and also in {tasks_passed} when each session was given its peers' task descriptions.

```mermaid
flowchart LR
    W["Separate clones"] -->|"merge late"| WF["{clones_passed} pass"]
    T["Clones with peers' tasks"] -->|"merge late"| TF["{tasks_passed} pass"]
    L["LangSpan, worktrees"] -->|"told of the changed call"| LP["{langspan_passed} pass"]
```

*Figure 1. The combined build before repair, at each of 2 and 5 sessions. The LangSpan arm used worktrees of one repository, not one shared checkout. LangSpan used {tokens_over_tasks} times the tokens of clones with task descriptions, and {tokens_over_clones} times those of separate clones. Claude Code, one Mac, {trials} trials: [evidence](docs/evidence/k1-private-decision/README.md).*

One shared checkout, LangSpan's default, shows no such gain yet, because there every session already edits the same files. On the same task, at 10 sessions the combined build passed before repair in {shared_langspan_passed} with LangSpan and in {shared_passed} without it, and LangSpan used {shared_tokens} times the tokens per accepted task, repair included ([evidence](docs/evidence/k1-shared-checkout-n10/README.md)).
