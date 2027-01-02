# Overview

Ergane is a macOS and Windows app that runs Claude Code, Codex, Antigravity, OpenCode, and Hermes in one place and gives them shared context and memory.

## What you can do

- **Run agents side by side.** Ergane runs the CLIs already installed on your computer, so your slash commands, approvals, and subscriptions work as they always do.
- **Share context across agents.** Every agent can read the project's conversations and summary. [Working context](https://ergane.work/docs/en/context.md)
- **Save rules to shared memory.** Save rules and preferences to memory and every agent can read them. [Memory](https://ergane.work/docs/en/memory.md)
- **Let agents delegate.** An agent can start other agents, review their work, and merge it. [Subagents](https://ergane.work/docs/en/subagents.md)
- **See how your code connects.** Explore files and functions as a graph and check what a change affects. [Code graph](https://ergane.work/docs/en/graph.md)
- **Keep your tools close.** Open files, Git, GitHub, a browser, mobile screens, and monitors next to your session.

## Desktop app and VS Code extension

Both use the same sessions, context, and memory. You can open the same session in both at once.

| Feature | Desktop app | VS Code extension |
|---|---|---|
| Sessions, context, memory | Yes | Yes |
| Subagents, orchestration | Yes | Yes |
| Character board, HTML viewer | Yes | Yes |
| Code graph commands for agents | Yes | Yes |
| Code graph screen | Yes | No |
| Files, editor, Git, GitHub | Yes | Uses the IDE |
| Browser, mobile, monitor | Yes | No |
| SSH remote | Yes | No |

## Terms

| Term | Meaning |
|---|---|
| Harness | A CLI that runs a model: Claude Code, Codex, Antigravity, OpenCode, or Hermes |
| Session | One conversation with a harness. Each opens in its own tab |
| Main session | A session you opened yourself |
| Subagent | A helper session started by the agent in a main session |
| Project | A folder opened in Ergane. Each project has its own context |
