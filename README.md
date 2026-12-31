<h1 align="center">
  <img src="packages/assets/brand/logo.png" width="250" alt="Ergane logo" /><br />
  Ergane
</h1>

<p align="center">
  <img alt="version 0.13.0" src="https://img.shields.io/badge/version-0.13.0-orange">
  <a href="https://github.com/h-taek/Ergane/blob/main/LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/License-MIT-green.svg"></a>
  <img alt="macOS Apple Silicon" src="https://img.shields.io/badge/macOS-Apple%20Silicon-4493F8">
  <a href="https://ergane.work/?lang=en"><img alt="Website: ergane.work" src="https://img.shields.io/badge/Website-ergane.work-2F4B8F.svg"></a>
</p>

<p align="center"><a href="https://github.com/h-taek/Ergane/blob/main/README.ko.md"><b>한국어</b></a></p>

<p align="center">
  Run Claude Code · Codex · Antigravity · OpenCode · Hermes in one workspace on a shared working context.<br />
  Switch models without explaining where you left off.
</p>

<p align="center">
  <a href="https://marketplace.visualstudio.com/items?itemName=h-taek.ergane"><b>Marketplace</b></a> ·
  <a href="https://open-vsx.org/extension/h-taek/ergane"><b>OpenVSX</b></a> ·
  <a href="https://github.com/h-taek/Ergane/releases"><b>Release</b></a>
</p>

<p align="center"><img src="packages/assets/readme/hero.png" alt="Ergane at work" width="960" /></p>

## Overview

Switching between Claude Code, Codex, Antigravity, OpenCode, and Hermes means explaining your progress from scratch every time you change models. Ergane opens these CLIs as tabs in one workspace and shares the record of the work between them. It is available as a macOS desktop app and an IDE extension.

## Features

The desktop app and the extension share the same sessions, records, and memory. Features marked (desktop app) work only in the desktop app.

<table>
<tr>
<td width="50%">
<h3>Context that survives a model switch</h3>
<p>The summary, the raw turns, and the memories holding what you have told the agents live in one place, shared by every connected agent.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-context.gif" alt="Continuing the work in another model tab" /></td>
</tr>
<tr>
<td width="50%">
<h3>Orchestration</h3>
<p>Hand over a plan, and the main agent splits the work and picks the right model for each subagent. Each one builds in its own isolated git worktree, and the result is merged after a different model reviews it.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-subagents.gif" alt="Splitting a plan across subagents, reviewing the work, and merging it" /></td>
</tr>
<tr>
<td width="50%">
<h3>Code graph</h3>
<p>Agents go straight to what calls a function and what a change would affect. The desktop app also shows how files and functions connect as a graph.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-graph.gif" alt="Seeing how files and functions connect in the code graph" /></td>
</tr>
<tr>
<td width="50%">
<h3>Character board</h3>
<p>Every session appears as a pixel-character card in one place. The character's motion tells you its state, and clicking a card takes you to that session.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-board.gif" alt="Pixel-character cards for every open window's sessions on the board" /></td>
</tr>
<tr>
<td width="50%">
<h3>Click to request changes</h3>
<p>Click an element on a page your agent made, attach a note, and send it to a session. In the desktop app, this also works on the web app you are developing.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-viewer.gif" alt="Selecting an element on a web page to request a change" /></td>
</tr>
<tr>
<td width="50%">
<h3>SSH remote (desktop app)</h3>
<p>Open another Mac's projects in the same list as your own. Sessions keep running on that Mac if the connection drops.</p>
</td>
<td width="50%"><img src="packages/assets/readme/feature-remote.gif" alt="Opening another Mac's project" /></td>
</tr>
</table>

### Also included

- Memory management — pin a memory, and every new session checks it first. Say "clean up memory" or run the `ergane-memory-cleanup` skill, and the agent shows a plan for tidying duplicates and outdated entries, then applies only what you approve.
- Development tools (desktop app) — an editor with diffs, terminals, Git and GitHub panels, a web browser, and mobile simulator screens, side by side with your sessions.
- Agents in the browser (desktop app) — agents open browser tabs, read pages, click, and type. They also use whatever you are signed in to in those tabs.
- Monitor (desktop app) — agents put progress and charts on cards and keep them updated.
- Remaining usage — see how much usage is left for Claude Code, Codex, and Antigravity, and when it resets.
- Sessions that reopen — reopen the IDE and each CLI picks up where it left off through its own resume feature. The same session can be open in the desktop app and an IDE at once.
- Sessions without a folder — run a session in `~/ergane/scratchpad` without choosing a project folder.
- Drag paths in — hold Shift and drop a file on the chat, and its path lands in the input line as `@path`. Explorer files, editor tabs, and files from outside the IDE all work.

## Install

An Apple Silicon Mac is required. The desktop app needs macOS 13.3 or later.

### Supported agents

Ergane runs the CLIs installed on your machine. At least one of the five is required.

[Claude Code](https://www.claude.com/product/claude-code) · [Codex](https://openai.com/codex) · [Antigravity](https://antigravity.google/product/antigravity-cli) · [OpenCode (2 or later)](https://opencode.ai) · [Hermes Agent](https://hermes-agent.nousresearch.com)

There is no server of ours and no separate account. Model costs stay inside the CLI subscriptions you already pay for. Permission prompts, tool approval, and session management stay the way each CLI does them.

### Desktop app

- Install from the terminal

  ```sh
  curl -fsSL https://ergane.work/install.sh | sh
  ```

- Install from a file — download `ergane-desktop-darwin-arm64-<version>.dmg` from [Release](https://github.com/h-taek/Ergane/releases) and install it.

### Extension

- Install from the Extensions view — search for 'Ergane' in VS Code, Cursor, or Antigravity IDE and install it. [Marketplace](https://marketplace.visualstudio.com/items?itemName=h-taek.ergane) · [OpenVSX](https://open-vsx.org/extension/h-taek/ergane)
- Install from a file — download `ergane-darwin-arm64-<version>.vsix` from [Release](https://github.com/h-taek/Ergane/releases) and install it.

### Getting started

- Desktop app — open the app, pick a folder, an agent, and a model, then send your first prompt.
- Extension — click the Ergane icon in the activity bar, then pick an agent from `+` in the Sessions panel.

## How it works

<p align="center"><img src="packages/assets/readme/architecture.png" alt="The desktop app and the IDE extension connect to core, which runs the agent harnesses and stores conversations and memory" width="800" /></p>

### The core process

A background process, one per Mac. It runs your installed agent harnesses in a terminal as they are and stores conversations and memory. The desktop app and the IDE extension are screens connected to core, so both can show the same session. Closing every screen ends core and the sessions it is running, and you can resume those sessions later.

### The ergane CLI

The command agents use to reach Ergane's features. The skills installed with it cover how to use it.

| Command | What it does |
|---|---|
| `ergane context` | Read the summary of the work so far |
| `ergane turns` | Read recent raw turns |
| `ergane memory` | Read and save memories |
| `ergane agent` | Run subagents, check their results, and merge their changes |
| `ergane graph` | Find what calls a function and what a change would affect |
| `ergane browser` | Operate browser tabs (desktop app) |

The full list of commands and settings is in the [Docs](https://ergane.work/docs?lang=en).

## Data and privacy

Everything is stored under `~/ergane/`, split per project folder. No Ergane file is written to your repository.

Ergane runs no server of its own. Your messages go through the CLIs you authenticated, to the backends those CLIs already talk to (Anthropic · OpenAI · Google). With OpenCode and Hermes, they go to the provider of the model you pick. When another CLI reads your context or memory, its provider receives that too. Background summaries run on the same CLIs, and the results are stored on your machine.

Beyond that, Ergane connects out to check remaining usage (Anthropic · OpenAI · Google), for app updates, the GitHub panel, and Git pushes (GitHub), and when an agent looks up model scores (llm-stats.com). There is no analytics and no telemetry. Session records, turn logs, memory, and terminal replay buffers are all local files.

<details>
<summary>Folder layout</summary>

```
~/ergane/
├── workspaces/<folder>-<hash>/
│   ├── workspace.json      ← sessions and state
│   ├── ir.json             ← the running summary
│   ├── turns.jsonl         ← raw turns
│   ├── archive/            ← previous snapshots
│   ├── sessions/<id>/      ← per-tab replay buffer (kept 7 days), hook signals
│   ├── orchestration/      ← orchestration ledger, one per plan
│   └── trees/<name>/       ← isolated subagent worktrees
├── settings.json           ← settings
├── logs/core.log           ← core process log
├── attachments/            ← files dropped into the chat
├── model-scores.json       ← model table (indexes, prices, tiers)
└── global/
    ├── profiles/default/   ← global memory (index: index.md)
    └── projects/<repo>/    ← project memory (index: index.md)
```

</details>

<details>
<summary>Files added to your agents' settings</summary>

Each agent's global settings file gains one marked block for the hooks and skills, and nothing else changes. OpenCode gets a plugin file instead, and Hermes gets a plugin folder plus the entries in `config.yaml` that turn it on. There are four skills: `ergane-cli`, `ergane-orchestration`, `ergane-memory-cleanup`, and `ergane-guide`.

```
~/.claude/settings.json              ~/.claude/skills/ergane-*/
~/.codex/hooks.json, config.toml     ~/.agents/skills/ergane-*/
~/.gemini/config/hooks.json          ~/.gemini/config/skills/ergane-*/
~/.config/opencode/plugins/ergane*   ~/.config/opencode/skills/ergane-*/
~/.hermes/plugins/ergane/   ~/.hermes/skills/ergane-*/   ~/.hermes/config.yaml
```

Codex also gets `~/.codex/rules/ergane.rules`, which lets a sandboxed Codex session run the Ergane command. `ergane uninstall` removes the hooks and skills.

</details>

## License

[MIT](LICENSE) © h-taek
