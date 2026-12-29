# Subagents

A subagent is a helper started by the agent in a main session. Use subagents to get a review from another provider's model or to run tasks in parallel.

## Start a subagent

Ask the agent.

```
Have Codex review these changes.
Start Codex and Antigravity, ask both the same question, and compare the answers.
Give the API docs research to a subagent while we keep going.
```

Each subagent appears under the main session in the left panel and opens in its own tab. You can follow its progress or send it input directly.

## Follow up

```
Is the subagent done?
Read the result and summarize it.
Tell it to add tests too.
Close it.
```

Send instructions to a subagent you stopped or whose tab you closed, and it reopens and carries on. One you asked the agent to close is deleted and can't be reopened.

> warn: Asking the agent to close a subagent deletes its conversation, isolated worktree, and branch. Closing only its tab keeps them.

## Choose a model

Name the model you want. Otherwise the CLI's default model is used, with `high` reasoning effort.

## Limits

- A subagent cannot start other subagents.
- A subagent cannot change long-term memories.
- Subagent conversations are not part of the project context.
