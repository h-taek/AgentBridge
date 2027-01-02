# Settings

Press [[⌘]][[,]], [[Ctrl]][[,]] or select the gear icon at the bottom of the left panel.

## General

| Setting | Default | Description |
|---|---|---|
| Language | System default | 한국어 or English |
| Restore window | On | Reopens your last projects and tabs |
| Confirm before closing | On | Asks before closing a session that is working |
| Automatic updates | On | Checks for and installs new versions. Select **Check for updates** to check now |
| Terminal | Default shell, hardware acceleration on | Shell, hardware acceleration |

Press [[⌘]][[=]] / [[⌘]][[-]], [[Ctrl]][[=]] / [[Ctrl]][[-]] to zoom the whole window and [[⌘]][[0]], [[Ctrl]][[0]] to reset it. The default is 90%.

## Agents

Shows the path, sign-in status, and hook and skill status of each harness.

Use **Launch arguments** to add options when a CLI starts. They apply from the next session you open. Options that Ergane manages, such as the model, session ID, and working folder, are ignored.

## Models

Set a tier for each model. [Orchestration](https://ergane.work/docs/en/orchestration.md) and summaries use tiers to choose models. The same model can have a different tier in each harness.

## Context

| Setting | Key | Default |
|---|---|---|
| Summary harness | `refine.policy` | `active` |
| Priority | `refine.priorityOrder` | `agy`, `codex`, `claude`, `opencode`, `hermes` |
| Fixed harness | `refine.fixedCli` | `agy` |
| Summary model | `refine.model` | `light` |
| Snapshots to keep | `memory.maxArchiveSnapshots` | `15` (5 to 100) |
| Saved response length | `turns.assistantDetail` | `compact` (5,000 characters) |

## Code graph

Turn the [code graph](https://ergane.work/docs/en/graph.md) on or off. The settings key is `codeGraph.enabled`, and it is on by default.

## Usage

View the plan, remaining usage, and time until reset for each harness. Usage also appears at the bottom of the left panel and refreshes every 5 minutes. Usage is not shown for OpenCode or Hermes.

## Appearance

Turn the snow effect on the new session screen on or off, adjust the window's transparency, and choose a code graph style.

| Setting | Default | Description |
|---|---|---|
| Monospace font | SF Mono (macOS), Cascadia Mono (Windows) | Used in terminals, the editor, and diffs |
| Terminal | 12 px, line height 1.1 | Font size, line height |
| Editor | 12 px, line height 1.5 | Font size, line height |
| Markdown preview | 13 px, line height 1.5 | Font size, line height |

## Diagnostics

View the versions of the app and its background program and how long the app has been running, open the log folder, and allow Web Inspector. Web Inspector is off by default.

## Settings file

Agent and context settings are stored in `~/ergane/settings.json` and shared with the VS Code extension.

```json
{
  "refine.policy": "priority",
  "refine.priorityOrder": ["agy", "codex", "claude", "opencode", "hermes"],
  "memory.maxArchiveSnapshots": 30
}
```
