# ergane command

Agents run these commands to use Ergane. You normally do not need to run them yourself.

> note: Commands work inside sessions opened by Ergane. To run one yourself, use the full path: `~/ergane/bin/ergane` on macOS or `~/ergane/bin/ergane.exe` on Windows.

## Context and memory

| Command | Action |
|---|---|
| `ergane context` | Read the project summary |
| `ergane turns --last <N>` | Read recent conversation. 3 turns by default |
| `ergane memory global` | List global memories |
| `ergane memory project` | List project memories |
| `ergane memory read <name>` | Read a memory |
| `ergane memory add` | Save a memory |
| `ergane memory update <name>` | Update a memory |
| `ergane memory delete <name>` | Delete a memory |

## Subagents

| Command | Action |
|---|---|
| `ergane agent models` | Models, tiers, and remaining usage |
| `ergane agent start` | Start a subagent |
| `ergane agent list` | List subagents and their status |
| `ergane agent check --wait` | Wait until a subagent finishes or fails |
| `ergane agent read <name>` | Read its conversation |
| `ergane agent diff <name>` | See its changes |
| `ergane agent send <name>` | Send more instructions. Reopens a stopped subagent |
| `ergane agent merge <name>` | Merge its changes |
| `ergane agent stop <name>` | End it. History and worktree are kept |
| `ergane agent close <name>` | End it and delete its history, worktree, and branch |

Main options for `agent start`:

| Option | Description |
|---|---|
| `--title`, `--prompt` | Title and instructions. Required |
| `--harness` | `claude` (default), `codex`, `agy`, `opencode`, or `hermes`. Separate several with commas |
| `--model`, `--effort` | Model and reasoning effort |
| `--isolate` | Run in an isolated worktree |

## Code graph

`<target>` is a file path, a function name, or `<file path>:<function name>`.

| Command | Action |
|---|---|
| `ergane graph query <word>` | Find files and functions by name |
| `ergane graph node <target>` | Its location and direct connections |
| `ergane graph callers <target>` | What calls it |
| `ergane graph callees <target>` | What it calls |
| `ergane graph impact <target>` | What a change to it affects |
| `ergane graph explore <target> <target>` | The calls that connect them |
| `ergane graph files [<folder>]` | List indexed files |
| `ergane graph affected <file>` | Tests affected by a change to the file |

## Desktop app only

| Command | Action |
|---|---|
| `ergane browser <action>` | Open, read, and operate browser tabs |
| `ergane monitor set` / `watch` | Add and update monitor cards |

## Diagnose and remove

| Command | Action |
|---|---|
| `ergane status` | Check hooks, skills, and the connection |
| `ergane uninstall` | Remove what Ergane added to CLI settings |
