[headline]
**{langspan_passed}** combined builds passed with LangSpan. **{clones_passed}** passed with separate clones. [The study](docs/evidence/k1-private-decision/README.md)

[measured]
**Hidden signature change.** Claude Code agents on one Mac worked on a function whose new signature only the changing agent knew. At {smaller_group} and at {larger_group} agents, the combined build passed before repair in {langspan_passed} trials with LangSpan, and in {clones_passed} with separate clones, with or without the peers' task descriptions. LangSpan used {tokens_over_tasks} times the tokens. {trials} trials. [Study](docs/evidence/k1-private-decision/README.md)

**Ten agents, one checkout.** Ten Claude Code agents shared one checkout. The build passed {shared_langspan_passed} with LangSpan and {shared_passed} without it. LangSpan used {shared_tokens} times the tokens per accepted task. [Study](docs/evidence/k1-shared-checkout-n10/README.md)

[faq]
**Does it cost more tokens?** Yes. In our studies LangSpan used {minimum_token_ratio} to {shared_tokens} times the tokens, including repairs. You pay for agents reading what their peers did.
