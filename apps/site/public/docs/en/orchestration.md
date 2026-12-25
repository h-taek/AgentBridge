# Orchestration

Split one plan across several subagents, review the results, and merge them. The main agent assigns and evaluates the work instead of implementing it.

## Start

Write a plan as a document, then run the `ergane-orchestration` skill. In Codex, use `$` instead of `/`.

```
/ergane-orchestration Build plan.md.
```

You can also say which models to use or how to review.

```
/ergane-orchestration Build plan.md. Use mostly light models and do the reviews yourself.
```

## What happens

1. **Check models:** the agent checks which models are available and how much usage is left.
2. **Split the work:** tasks that touch different files run in parallel. Tasks that overlap run in order.
3. **Choose models:** it picks a tier that fits each task, then compares scores and prices within that tier.
4. **Review:** a different subagent reviews the work, using another provider's model when possible.
5. **Fix:** problems go back to the subagent that wrote the code.
6. **Final review:** the whole result is reviewed again after merging.

## Model tiers

Set a tier for each model in **Settings > Models**. Tiers start empty. When orchestration starts, the agent asks you to choose a tier for any model without one.

| Tier | Used for |
|---|---|
| `frontier` | Plan reviews and final reviews. Always asks for approval first |
| `smart` | Work that needs design judgment, reviews of risky changes |
| `standard` | General implementation, research, and reviews |
| `light` | Simple tasks |
| `off` | Not used |

The agent gets scores and prices from [llm-stats.com](https://llm-stats.com/leaderboards/llm-leaderboard).

> note: Running several agents at once consumes your subscription usage quickly. For small tasks, one [subagent](https://ergane.work/docs/en/subagents.md) is enough.
