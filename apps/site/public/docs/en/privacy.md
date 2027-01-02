# Data and privacy

Ergane needs no account and has no server of its own. Your work stays on your computer.

## Where data is stored

| Location | Contents |
|---|---|
| `~/ergane/workspaces` | Conversations, summaries, snapshots, the code graph index, and isolated worktrees for each project |
| `~/ergane/global` | Memory |
| `~/ergane/attachments` | Attachments |
| `~/ergane/settings.json` | Settings |
| `~/Library/Application Support/com.h-taek.ergane` (macOS), `%APPDATA%\com.h-taek.ergane` (Windows) | Desktop app settings and window state |

Conversations and memories are plain files and are not encrypted.

## What leaves your computer

| Destination | When |
|---|---|
| Each CLI's model provider | When sessions, subagents, or summaries run |
| Anthropic, OpenAI, Google | When checking remaining usage |
| GitHub | App updates, the GitHub panel, and Git pushes |
| llm-stats.com | When an agent looks up model scores |

> note: When a different harness reads your context or memory, that content is sent to that harness's model provider.

## What is deleted automatically

- Attachments: after 30 days
- Session terminal output: 7 days after last use. The conversation is kept and you can still resume it
- Snapshots: oldest first, once you pass the limit

## What Ergane adds to CLI settings

Ergane adds hooks and skills to each CLI's global settings so it can save conversations and agents can run its commands. It does not add files to your project folders.

| Harness | Location |
|---|---|
| Claude Code | `~/.claude/settings.json`, `~/.claude/skills` |
| Codex | `~/.codex`, `~/.agents/skills` |
| Antigravity | `~/.gemini/config` |
| OpenCode | `~/.config/opencode/plugins`, `~/.config/opencode/skills` |
| Hermes | `~/.hermes/plugins/ergane`, `~/.hermes/skills`, `~/.hermes/config.yaml` (on Windows, under `%LOCALAPPDATA%\hermes`) |

## Remove Ergane completely

1. Quit Ergane and close every open IDE window.
2. Run `~/ergane/bin/ergane uninstall` in a terminal (on Windows, `~/ergane/bin/ergane.exe uninstall`) to remove what Ergane added to CLI settings.
3. Delete the app and the extension.
4. To delete conversations and memory too, delete the `~/ergane` folder.
