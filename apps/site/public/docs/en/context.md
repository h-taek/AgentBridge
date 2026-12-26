# Working context

Ergane collects the conversations of every main session in a project and summarizes them as they grow. Any agent can continue the work in a new session.

## How it works

1. Each time a response finishes, the conversation is saved to the project.
2. As conversations build up, Ergane summarizes them in the background into goals, decisions, remaining work, files, commands, and tests.
3. Agents read the summary and the original conversation only when needed. They are not added to your prompts automatically.

## Refer to earlier work

Ask the way you normally would.

```
Continue what we were doing earlier.
What did Codex say about this?
Why did we stop rounding fares?
```

The agent reads the summary with `ergane context` and the original conversation with `ergane turns`.

## View the context

Select **Context** in the left panel.

| Tab | Contents |
|---|---|
| Summary | The current summary |
| Conversations | Conversations not summarized yet |
| Snapshots | Previous summaries. Keeps 15 by default |

## Summary settings

Ergane summarizes automatically once 6 new turns accumulate, or 4 if they are long. To run it now, select the Summarize now icon at the top right of the Context screen.

Choose which harness writes summaries in **Settings > Context > Summary harness**.

| Value | Behavior |
|---|---|
| Current session’s harness (default) | Uses the harness of the current session |
| Priority | Tries harnesses in your order and moves on if one is unavailable |
| Fixed | Always uses the same harness |
| Off | Does not summarize. Conversations are still saved |

Use **Summary model** to choose the [tier](https://ergane.work/docs/en/orchestration.md) of the model that writes summaries. The default is `light`. If a harness has no model in that tier, its default model is used.

> note: Summaries count against your CLI subscription usage. To keep usage low, set a small model to the `light` tier in **Settings > Models**.

## Reset the context

Open the more (⋯) menu at the top right of the Context screen and select **Reset context**. This deletes the summary, conversations, and snapshots. Memory is kept.

> warn: A reset cannot be undone.

## What is not saved to the project context

- CLIs you run in a terminal tab
- Sessions opened outside Ergane
- Subagent conversations, which are stored with each subagent
