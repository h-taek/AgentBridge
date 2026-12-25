# Long-term memory

Save what is worth remembering, such as your working preferences and project rules. Every agent reads the same memory.

## Save a memory

Tell the agent.

```
Always write commit messages in English. Remember that.
Remember that the test server address is in docs/servers.md.
Forget the commit message rule.
```

The agent in a main session saves, updates, or deletes the memory right away. Subagents cannot change memories.

## Scopes and types

| Scope | Applies to |
|---|---|
| Global | Every project |
| Project | The current repository, identified by its Git remote, or by folder path if there is none |

| Type | What it holds |
|---|---|
| User | Your role, expertise, and preferences |
| Feedback | How you want work to be done |
| Project | Ongoing work, goals, and constraints |
| Reference | Where to find external resources such as docs and dashboards |

## Pin to session start

Every session gets a list of memories, and the agent reads the ones that are relevant. Pin the rules it should always read. In **Memory**, select the pin icon on an item so agents always read its full text before their first answer.

> note: Memory is delivered as instructions, so a model may not always follow it. Use the CLI's permission settings for anything that must be blocked.

## Edit by hand

Memories are Markdown files in `~/ergane/global`. Select the folder icon on the Memory screen to open the folder, then edit them in any editor.

## Clean up

```
Clean up my memory.
```

The agent finds duplicate and outdated items, shows you a plan, and applies only what you approve. This covers global memory and the memory of every project.
