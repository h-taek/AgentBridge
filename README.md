<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://github.com/h-taek/AgentBridge/raw/main/packages/assets/brand/agentbridge-dark.png" />
    <img src="packages/assets/brand/agentbridge-light.png" width="220" alt="AgentBridge logo" />
  </picture>
</p>

<h1 align="center">AgentBridge</h1>

<p align="center">
  <img alt="version 0.13.0" src="https://img.shields.io/badge/version-0.13.0-orange">
  <a href="https://github.com/h-taek/AgentBridge/blob/main/LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/License-MIT-green.svg"></a>
  <img alt="macOS Apple Silicon" src="https://img.shields.io/badge/macOS-Apple%20Silicon-4493F8">
</p>

<p align="center"><a href="https://github.com/h-taek/AgentBridge/blob/main/README.ko.md"><b>한국어</b></a></p>

<p align="center">
  Run Claude Code · Codex · Antigravity in one workspace on a shared working context.<br />
  Switch models without explaining where you left off.
</p>

<p align="center">
  <a href="https://marketplace.visualstudio.com/items?itemName=h-taek.agentbridge"><b>Marketplace</b></a> ·
  <a href="https://open-vsx.org/extension/h-taek/agentbridge"><b>OpenVSX</b></a> ·
  <a href="https://github.com/h-taek/AgentBridge/releases"><b>Release</b></a>
</p>

<p align="center"><img src="packages/assets/readme/hero.png" alt="AgentBridge at work" width="960" /></p>

## What it solves

Switching between Claude Code, Codex, and Antigravity means explaining your progress from scratch every time you change models. AgentBridge opens the three CLIs as tabs in one workspace on a shared record of the work: a running summary, the raw turns behind it, and long-term memory about you and the repository.

That record is never pushed into the prompt. A session starts with only the location of the memory index (one line per memory), and the agent pulls what it needs through the `agentbridge` command.

## Who it is for

- People who repeat the same explanation while moving between the three CLIs
- People who want several agents on the same task in one window
- People who want to use the CLIs and subscriptions they already have, with no new account or server

## Features

<table>
<tr>
<td width="50%">
<h3>Character board</h3>
<p>A board in the right sidebar shows open sessions across windows and recently active closed main sessions as pixel-character cards in one place. The character's motion tells you whether a session is working, done, quiet or idle, and clicking a card takes you to that session.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-board.gif" alt="Pixel-character cards for every open window's sessions on the board" /></td>
</tr>
<tr>
<td width="50%">
<h3>One workspace, three agents</h3>
<p>Claude Code, Codex, and Antigravity tabs run side by side. The session tree shows which sessions are working and which have finished.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-workspace.gif" alt="Session tree with three model tabs" /></td>
</tr>
<tr>
<td width="50%">
<h3>Context that survives a model switch</h3>
<p>The summary, the raw turns, and what you have told the agents live in one record, and a new tab pulls only the part it needs — so you do not restate the situation. Nothing is injected into each turn's prompt, so recent turns are not pushed out.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-context.gif" alt="Continuing the work in another model tab" /></td>
</tr>
<tr>
<td width="50%">
<h3>Agents that launch agents</h3>
<p>Ask the agent you are talking to for a helper. The helper opens in its own pane, nested under the parent session, and the parent sends follow-up instructions and reads what the helper recorded. Split the work across helpers, and the agent picks a model for each role from the model table and the tiers you set, and has a different model review each step. You can also have the agent open a new main session tab that is not tied to the current conversation.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-subagents.gif" alt="Launching a subagent and collecting its result" /></td>
</tr>
<tr>
<td width="50%">
<h3>Isolated worktrees</h3>
<p>A helper can run in its own git worktree, so two agents editing the same file never collide. While it runs, the worktree appears in the built-in source control view; when it finishes, the changes land in one go — and if a single conflict shows up, nothing lands and your folder is left as it was.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-worktree.gif" alt="An isolated worktree in the built-in source control view" /></td>
</tr>
<tr>
<td width="50%">
<h3>One memory for every agent</h3>
<p>Claude Code, Codex, and Antigravity save what they learn about you and the repository to AgentBridge memory instead of their own memory features, so all three share it. Each memory holds one fact with a one-line description and a type, and the agent saves, updates, and deletes memories as it works. Pin a memory, and every new session reads it first. Say "clean up memory," and the agent shows a plan to merge duplicates, refresh stale facts, and tidy descriptions, and applies only what you approve.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-memory.gif" alt="Long-term Memory panel" /></td>
</tr>
<tr>
<td width="50%">
<h3>HTML viewer</h3>
<p>View HTML pages created by agents inside the IDE without opening a browser. Click an element on the page to attach a note and send it to a session.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-viewer.gif" alt="Selecting an element in the HTML viewer and sending feedback" /></td>
</tr>
</table>

### Also included

- Your CLIs, your subscriptions — no server of ours, no separate account. Model costs stay inside the CLI subscriptions you already pay for.
- Subscription quota display — remaining subscription quota for Claude Code, Codex, and Antigravity appears as icons under the Sessions header. Hover for a tooltip with the weekly remaining quota and reset time.
- Your project folder untouched — hooks and skills install into your own agent settings. No AgentBridge file is written to the repository.
- Cheap background work — summaries run headless on a CLI you pick. A CLI whose quota has run out is skipped and the next one takes over.
- Drag paths in — hold Shift and drop a file on the chat, and its path lands in the input line as `@path`. Explorer files, editor tabs, and files from outside the IDE all work.
- Sessions that reopen — reopen the IDE and each CLI picks up where it left off through its own `--resume`.
- One session in several windows — the same session can be open in more than one window at once.
- CLI behavior preserved — permission prompts, tool approval, and session management stay the way each CLI does them.

## Supported agents

AgentBridge runs the CLIs installed on your machine. At least one of the three is required.

| Agent | Command | Install |
|---|---|---|
| Claude Code | `claude` | [claude.com/product/claude-code](https://www.claude.com/product/claude-code) |
| Codex | `codex` | [openai.com/codex](https://openai.com/codex) |
| Antigravity | `agy` | [antigravity.google](https://antigravity.google/product/antigravity-cli) |

To authenticate, run each CLI once and follow its prompts. Antigravity uses `agy /auth`.

Background work runs on the CLI you are talking to by default. To run it on Antigravity's free quota instead, install and authenticate Antigravity (`agy`) and set `refine.policy` to `priority` in the settings file. When Antigravity is unavailable, the next CLI in `refine.priorityOrder` takes over.

## Install

Search for 'AgentBridge' in the extensions tab. Cursor, Antigravity IDE, and Windsurf use their own extensions tab the same way.

[Marketplace](https://marketplace.visualstudio.com/items?itemName=h-taek.agentbridge) · [OpenVSX](https://open-vsx.org/extension/h-taek/agentbridge) · [Release](https://github.com/h-taek/AgentBridge/releases)

### Getting started

Once installed, an AgentBridge icon appears in the activity bar. Clicking it opens three panels in the sidebar: Sessions, Context, and Long-term Memory.

1. Press the `+` button in the Sessions panel title bar. The AgentBridge icon at the top right of an editor tab does the same thing.
2. Pick a model from the list, and a chat tab opens with that CLI already running.
3. Sessions collect in the Sessions panel. Click one to reopen it, or hover a row to rename or delete it. The name is the one the agent gave the session, and renaming it renames it in the agent too. Deleting it also deletes the agent's own conversation.
4. The Context panel holds the running summary and the raw turns; the Long-term Memory panel lists the memories, pinned first and then by type.

When you need a helper, just say so to the agent in the chat tab. Launching one, checking on it, reading its result, and merging its changes are already in its skills.

## How it works

- Your local CLIs, run directly — AgentBridge starts the CLIs you have already authenticated in a terminal session of its own. No relay server sits in between.
- One program for every window — a single local AgentBridge program holds the sessions and the records, and every IDE window attaches to it. It stops shortly after the last window closes.
- Context on demand — a session starts with only the location of the memory index rather than a copy of your memory. The agent pulls the summary, recent turns, or memories it needs, so the prompt stays small and the record stays whole.
- Your project folder intact — hooks and skills install into a marked block inside your own settings, leaving the rest alone. Everything is stored under `~/agentbridge/`, and `agentbridge uninstall` removes the hooks and skills.
- Shift-drag to insert paths — the chat intercepts a drag ahead of the IDE only while Shift is held. Paths from the explorer and editor tabs are read as they are; files from outside the IDE are copied into `~/agentbridge/attachments/` and that path is inserted. The notation is `@path`, which all three CLIs understand.

## Settings

`~/agentbridge/settings.json` (open it with **AgentBridge: Open Settings**):

| Key | Default | Description |
|---|---|---|
| `refine.policy` | `active` | Policy for picking the CLI that handles background work |
| `refine.priorityOrder` | `[agy, codex, claude]` | CLI try order under the `priority` policy |
| `refine.fixedCli` | `agy` | CLI pinned under the `fixed` policy |
| `turns.assistantDetail` | `compact` | How much of each answer to keep in the turn record |
| `memory.maxArchiveSnapshots` | `15` | How many previous snapshots to keep |
| `launchArgs.claude` · `.codex` · `.agy` | `[]` | Arguments added to that CLI when a tab opens (for example `["--remote-control"]`) |

IDE settings (`settings.json` or the settings UI):

| Key | Default | Description |
|---|---|---|
| `agentbridge.session.confirmClose` | `true` | Ask before closing a session tab that is still working |
| `agentbridge.board.cardSize` | `medium` | Card size on the Character board (`small` · `medium` · `large`) |

## Where data lives

Everything is stored under `~/agentbridge/`, split per project folder.

```
~/agentbridge/
├── workspaces/<folder>-<hash>/
│   ├── workspace.json      ← sessions and state
│   ├── ir.json             ← the running summary
│   ├── turns.jsonl         ← raw turns
│   ├── archive/            ← previous snapshots
│   ├── sessions/<id>/      ← per-tab replay buffer (kept 7 days), hook signals
│   ├── orchestration/      ← orchestration ledger, one per plan
│   └── trees/<name>/       ← isolated subagent worktrees
├── settings.json           ← settings
├── logs/core.log           ← AgentBridge program log
├── attachments/            ← files dropped into the chat
├── model-scores.json       ← model table (indexes, prices, tiers)
└── global/
    ├── profiles/default/   ← global memory (index: index.md)
    └── projects/<repo>/    ← project memory (index: index.md)
```

Each agent's global settings file gains one marked block for the hooks and skills, and nothing else changes.

```
~/.claude/settings.json          ~/.claude/skills/agentbridge-cli, agentbridge-orchestration, agentbridge-memory-cleanup/
~/.codex/hooks.json, config.toml   ~/.agents/skills/agentbridge-cli, agentbridge-orchestration, agentbridge-memory-cleanup/
~/.gemini/config/hooks.json      ~/.gemini/config/skills/agentbridge-cli, agentbridge-orchestration, agentbridge-memory-cleanup/
```

Codex also gets `~/.codex/rules/agentbridge.rules`, which lets a sandboxed Codex session run the AgentBridge command.

## Privacy

AgentBridge runs no server of its own. Your messages go through the CLIs you authenticated, to the backends those CLIs already talk to (Anthropic · OpenAI · Google). Background summaries run on the same CLIs, and the results are stored on your machine.

Nothing else leaves your machine. There is no analytics, no telemetry, no third-party service. Session records, turn logs, memory, and terminal replay buffers are all local files.

## License

[MIT](LICENSE) © h-taek
