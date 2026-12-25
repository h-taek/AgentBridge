# Isolated worktrees

Give each subagent its own Git worktree so several agents can edit the same files independently.

## Use worktrees

```
Start two subagents in worktrees and build option A and option B.
```

Each subagent gets a worktree and an `ergane/<name>` branch from the current commit. Files in your original folder do not change.

> note: Uncommitted changes and files ignored by Git are not included in the worktree, and dependencies are not installed.

## See the changes

When you select a subagent's tab, the **Git** panel shows the changes in its worktree.

## Merge

```
Merge the one Codex made.
```

The changes are applied to your original folder.

- Either everything is applied or nothing is. If there is a conflict, your folder is left unchanged and the conflicting files are listed.
- Nothing is committed. Review the changes and commit them yourself.
- You cannot merge only some of the files.
