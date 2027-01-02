# Sessions

A session is one conversation with a harness. Each session has its own tab, and you can close it and resume later.

## Open a new session

Press [[⌘]][[N]], [[Ctrl]][[N]] or select **New session** in the left panel.

| Option | Description |
|---|---|
| Folder | The project to work in. Defaults to **No folder** |
| Harness | Claude, Codex, Antigravity, OpenCode, or Hermes. Harnesses that are not installed cannot be selected |
| Model | **Default** uses the model set in the CLI |
| Reasoning effort | Shows only the levels the model supports |

To open a session without a first prompt, select **+** next to a project name and choose a harness.

> note: **No folder** sessions run in `~/ergane/scratchpad` and share one context and project memory. Find them under **Recent** in the left panel.

## Session status

The left panel, tabs, and character board show the status of each session.

| Status | Meaning |
|---|---|
| Working | The agent is responding |
| Done | The response finished and you have not checked it yet |
| Failed | The response stopped due to an error, such as a usage limit or API error |
| Unknown | No output for over a minute during a response. The agent may be waiting for approval |
| Idle | Nothing new |

## Resume a session

Select a closed session in the left panel. Ergane uses the CLI's own resume feature to load the conversation. When you reopen the app, your last projects and tabs are restored.

## Rename a session

Right-click a session and select **Rename**. The name stored in the CLI changes too.

## Close and delete

Closing a tab ends the session but keeps its history. If the same session is open in several windows, it ends when you close its tab in the last one. Ergane asks for confirmation before it closes a session that is still working.

To remove a session completely, right-click it and select **Delete session**.

> warn: Deleting a session also deletes the conversation stored in the CLI, its subagents, isolated worktrees, and attachments. This cannot be undone. Conversations already saved to the project context remain.
