=== overview | Get started | Overview
Ergane is a macOS and Windows app that runs Claude Code, Codex, Antigravity, OpenCode, and Hermes in one place and gives them shared context and memory.

@demo HERO 0

## What you can do

- **Run agents side by side.** Ergane runs the CLIs already installed on your computer, so your slash commands, approvals, and subscriptions work as they always do.
- **Share context across agents.** Every agent can read the project's conversations and summary. [Working context](#/context)
- **Save rules to shared memory.** Save rules and preferences to memory and every agent can read them. [Memory](#/memory)
- **Let agents delegate.** An agent can start other agents, review their work, and merge it. [Subagents](#/subagents)
- **See how your code connects.** Explore files and functions as a graph and check what a change affects. [Code graph](#/graph)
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

=== install | Get started | Install
Install the desktop app, the VS Code extension, or both.

## Requirements

- An Apple Silicon Mac with macOS 13.3 or later, or a Windows 11 x64 PC
- At least one of these CLIs

| Harness | Command | Sign in |
|---|---|---|
| Claude Code | `claude` | On first run |
| Codex | `codex` | On first run |
| Antigravity | `agy` | `agy /auth` |
| OpenCode 2 or later | `opencode` | Connect a model provider or local model in OpenCode |
| Hermes | `hermes` | Connect a model provider or local model with `hermes model` |

> note: Ergane does not install the CLIs. Install them first, then run each one once in a terminal to sign in.

## Desktop app

### macOS

Run in a terminal:

```
curl -fsSL https://ergane.work/install.sh | sh
```

Or download it yourself:

1. Download `ergane-desktop-darwin-arm64-<version>.dmg` from [GitHub Releases](https://github.com/h-taek/Ergane/releases).
2. Open the file and install Ergane.
3. Launch Ergane.

### Windows

Run in PowerShell:

```
irm https://ergane.work/install.ps1 | iex
```

Or download `ergane-desktop-windows-x64-<version>-setup.exe` from [GitHub Releases](https://github.com/h-taek/Ergane/releases), open it, and follow the installer. If Windows shows a protection prompt, select **More info > Run anyway**.

New versions install automatically and take effect when you restart the app. You can turn off automatic updates in **Settings > General**.

## VS Code extension

Search for **Ergane** in the Extensions view and install it. It works in VS Code 1.106 or later, Antigravity, and Cursor.

- [Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=h-taek.ergane)
- [Open VSX](https://open-vsx.org/extension/h-taek/ergane)

See [VS Code extension](#/vscode) for usage details.

## Upgrade from AgentBridge

Ergane is the new name for AgentBridge. On first launch, it moves your sessions, conversation history, memory, and settings from `~/agentbridge` to `~/ergane`.

> note: Your data cannot be moved while AgentBridge is running. Update or uninstall the AgentBridge extension, then reload every open IDE window.

=== quickstart | Get started | Quickstart
Open a session, switch agents, save a memory, and start a subagent.

## 1. Open a session

1. Launch Ergane and press [[⌘]][[N]], [[Ctrl]][[N]].
2. Choose a folder. Leave it as **No folder** if you only want to ask a question.
3. Choose a harness. Optionally, choose a model and reasoning effort.
4. Describe the task and press [[Enter]].

A session tab opens and runs the CLI you chose. From here it works just as it does in your terminal.

## 2. Continue with another agent

Open a new session in the same project with a different harness, then ask:

```
Pick up where Claude left off.
```

The agent reads the project summary and recent conversation, then continues. You do not need to paste anything.

## 3. Save a memory

```
Always check with me before you commit. Remember that.
```

The agent saves this to memory. From the next session on, the other agents read it too. Open **Memory** in the left panel to see what is saved.

## 4. Start a subagent

```
Have Codex review the current changes.
```

The agent starts a Codex session as a subagent, reads its report when it finishes, and tells you the result.

## 5. Ask how to use Ergane

```
How do I connect to another computer over SSH in Ergane?
```

The agent looks up these docs and answers.

## Next steps

- [Sessions](#/sessions): open, resume, and delete sessions
- [Working context](#/context): when conversations are summarized and which model writes the summary
- [Orchestration](#/orchestration): split one plan across several agents

=== sessions | Basics | Sessions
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

=== layout | Basics | Tabs and split view
Open sessions, terminals, files, and browsers in tabs, and use split view to see them side by side.

@demo CARDS 0

## Window layout

| Area | Contents |
|---|---|
| Left panel | Menu, projects and sessions, usage |
| Project tabs | Open projects, at the top of the window |
| Center | Session, terminal, file, diff, PR, browser, mobile, and monitor tabs |
| Right panel | Files, Git, GitHub |

Press [[⌘]][[B]], [[Ctrl]][[B]] to show or hide the left panel.

## Open a project

Select **+** next to **Projects** in the left panel and choose **Open folder**, or drag a folder into the window.

A project stays in the left panel after you close its tab. If you move or rename the folder on the same disk, its sessions and context move with it.

To change the name shown in Ergane, right-click a project in the left panel and select **Rename**. The folder on disk keeps its name.

To delete a project, right-click it and select **Delete project**.

> warn: Deleting a project also deletes its sessions, context, isolated worktrees, and the conversations stored in the CLIs. This cannot be undone. Files in the project folder are not deleted.

## Split a tab

Drag a tab to the left, right, top, or bottom edge of the tab area. A gray area shows where it will go. You can also right-click a tab and select **Split right** or **Split down**.

Press [[⌘]][[\]], [[Ctrl]][[\]] to split the current tab to the right. Drag the divider to resize.

## Lock a tab group

When a group is locked, new tabs such as files and browsers open in another group. Use the lock at the right end of the tab bar to lock or unlock a group. The group where sessions open starts locked.

## New window

Right-click a tab and select **Move to new window** to open it in a separate window. When you close that window, its tabs return to the main window.

## View two projects

Press [[⌥]][[⌘]][[\]], [[Ctrl]][[Alt]][[\]] and choose a project to view side by side. Press it again to close the split.

## Terminal tabs

Press [[Ctrl]][[`]] to open a regular shell in the project folder. Terminal output is not saved to the project context.

=== board | Basics | Character board
The board shows your sessions as pixel characters, so you can see at a glance which are working and which are done.

@demo HERO 3

## Open the board

- **Desktop app:** select the home icon to the left of the project tabs.
- **VS Code:** select the board icon at the top of the Sessions panel.

## Use the cards

| Action | Result |
|---|---|
| Click a card | Open the session |
| Click the session name | Rename the session |
| Click the project name | Change the name shown on the board |
| Drag to the hidden-cards slot (eye icon) | Hide the card. Select the slot to see hidden cards |
| [[Shift]] + click | Select several cards to hide or show together |

## Which sessions appear

The board shows open sessions and main sessions used in the last 24 hours. If a project has none, it shows the most recent main session from the last two weeks. Closed subagents do not appear.

=== search | Basics | Search and command palette
Find sessions, past conversations, files, and commands in one place.

@demo CARDS 1

## Search

Press [[⌘]][[K]], [[Ctrl]][[K]] and type. Press [[Enter]] to open a result, or [[⌘]][[Enter]], [[Ctrl]][[Enter]] to open it in a split.

| Group | What it searches |
|---|---|
| Sessions | Session names in open projects |
| Conversations | Conversations, summaries, and snapshots stored by Ergane |
| Files | File names in the current project, except files ignored by Git |
| Commands | Every app command |

## Command palette

Press [[⇧]][[⌘]][[P]], [[Ctrl]][[Shift]][[P]], or type `>` at the start of the search box. Commands without a shortcut are available here too.

## Open by path

Press [[⇧]][[⌘]][[G]], [[Ctrl]][[Shift]][[G]], or type `$` at the start of the search box, then enter a file path. You can also open files outside the project.

=== attachments | Basics | Attachments
Attach images and files to a session, and reuse them from the library.

## Attach to a session

- **Paste:** copy an image and paste it into the session.
- **Drag:** hold [[Shift]] and drop a file into the session. Its path is inserted as `@path`.
- **New session screen:** select **+** at the left of the input box.

> note: If you drop a file without holding [[Shift]], it opens in a new tab.

## Library

**Library** in the left panel shows attachments from every project. Select **Add to session input** in a card's menu to attach it again.

Attachments are stored in `~/ergane/attachments` and deleted automatically after 30 days.

=== context | Context and memory | Working context
Ergane collects the conversations of every main session in a project and summarizes them as they grow. Any agent can continue the work in a new session.

@demo TOUR 0

## How it works

1. Each time a response finishes, the conversation is saved to the project.
2. As conversations build up, Ergane summarizes them in the background into goals, decisions, remaining work, files, commands, and tests.
3. Agents read the summary and the original conversation only when needed. They are not added to your prompts automatically.

## Refer to earlier work

Ask the way you normally would.

```
Continue what we were doing earlier.
What did Codex say about this?
Why did we stop rounding fares?
```

The agent reads the summary with `ergane context` and the original conversation with `ergane turns`.

## View the context

Select **Context** in the left panel.

| Tab | Contents |
|---|---|
| Summary | The current summary |
| Conversations | Conversations not summarized yet |
| Snapshots | Previous summaries. Keeps 15 by default |

## Summary settings

Ergane summarizes automatically once 6 new turns accumulate, or 4 if they are long. To run it now, select the Summarize now icon at the top right of the Context screen.

Choose which harness writes summaries in **Settings > Context > Summary harness**.

| Value | Behavior |
|---|---|
| Current session’s harness (default) | Uses the harness of the current session |
| Priority | Tries harnesses in your order and moves on if one is unavailable |
| Fixed | Always uses the same harness |
| Off | Does not summarize. Conversations are still saved |

Use **Summary model** to choose the [tier](#/orchestration) of the model that writes summaries. The default is `light`. If a harness has no model in that tier, its default model is used.

> note: Summaries count against your CLI subscription usage. To keep usage low, set a small model to the `light` tier in **Settings > Models**.

## Reset the context

Open the more (⋯) menu at the top right of the Context screen and select **Reset context**. This deletes the summary, conversations, and snapshots. Memory is kept.

> warn: A reset cannot be undone.

## What is not saved to the project context

- CLIs you run in a terminal tab
- Sessions opened outside Ergane
- Subagent conversations, which are stored with each subagent

=== memory | Context and memory | Memory
Save what is worth remembering, such as your working preferences and project rules. Every agent reads the same memory.

@demo TOUR 1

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

=== subagents | Multiple agents | Subagents
A subagent is a helper started by the agent in a main session. Use subagents to get a review from another provider's model or to run tasks in parallel.

@demo HERO 1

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

=== worktrees | Multiple agents | Isolated worktrees
Give each subagent its own Git worktree so several agents can edit the same files independently.

@demo TOUR 4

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

=== orchestration | Multiple agents | Orchestration
Split one plan across several subagents, review the results, and merge them. The main agent assigns and evaluates the work instead of implementing it.

@demo TOUR 5

## Start

Write a plan as a document, then run the `ergane-orchestration` skill. In Codex, use `$` instead of `/`.

```
/ergane-orchestration Build plan.md.
```

You can also say which models to use or how to review.

```
/ergane-orchestration Build plan.md. Use mostly light models and do the reviews yourself.
```

## What happens

1. **Check models:** the agent checks which models are available and how much usage is left.
2. **Split the work:** tasks that touch different files run in parallel. Tasks that overlap run in order.
3. **Choose models:** it picks a tier that fits each task, then compares scores and prices within that tier.
4. **Review:** a different subagent reviews the work, using another provider's model when possible.
5. **Fix:** problems go back to the subagent that wrote the code.
6. **Final review:** the whole result is reviewed again after merging.

## Model tiers

Set a tier for each model in **Settings > Models**. Tiers start empty. When orchestration starts, the agent asks you to choose a tier for any model without one.

| Tier | Used for |
|---|---|
| `frontier` | Plan reviews and final reviews. Always asks for approval first |
| `smart` | Work that needs design judgment, reviews of risky changes |
| `standard` | General implementation, research, and reviews |
| `light` | Simple tasks |
| `off` | Not used |

The agent gets scores and prices from [llm-stats.com](https://llm-stats.com/leaderboards/llm-leaderboard).

> note: Running several agents at once consumes your subscription usage quickly. For small tasks, one [subagent](#/subagents) is enough.

=== files | Developer tools | Files and editor
View and edit the files in your project. Available in the desktop app.

## Files panel

Select **Files** in the right panel. Select a file to open it in an editor tab.

Right-click to create files and folders, rename, copy paths, or delete. Deleted files go to the Trash. Drag files from Finder or File Explorer to the **Files** panel to copy them into the project. Drag a file to another folder in the panel to move it.

## Sections and outside folders

You can group files and folders into sections, and show folders from outside the project. This changes only the display. Files on disk stay where they are.

```
Add a Docs section to the file panel with docs and README.
```

To change it yourself, select **Edit project** at the bottom of the panel.

| Menu item | Action |
|---|---|
| Add folder to project | Show a folder from outside the project |
| Open project layout file | Edit `layout.json`, which holds the sections and folders |

`layout.json` looks like this. Use relative paths for items inside the project and absolute paths for items outside it.

```json
{
  "folders": ["/Users/me/dev/shared"],
  "sections": [{ "name": "Docs", "items": ["docs", "README.md"] }]
}
```

## Editor

An editor with syntax highlighting and in-file search. Changes save automatically one second after you stop typing.

If an agent changes the same file before your changes are saved, autosave stops and you choose what to do.

| Choice | Result |
|---|---|
| Compare | See the differences |
| Use disk version | Use the agent's changes |
| Keep mine | Save your version |

> note: Language servers and debuggers are not supported.

## Supported files

| Kind | Formats and features |
|---|---|
| Markdown | Switch between preview and source |
| CSV, TSV, JSONL, NDJSON | Switch between table and source, edit cells |
| Images | JPG, PNG, GIF, WebP, AVIF, SVG, BMP, ICO |
| Video and audio | MP4, WebM, MP3, WAV, OGG |
| PDF | View only |
| Jupyter notebooks | Edit and run cells. Requires `ipykernel` in your Python environment |

=== graph | Developer tools | Code graph
See how your files and functions connect, and find what a change affects.

@demo HERO 2

## What the graph shows

Select **Code graph** in the left panel to open the whole graph of the current project.

| Element | Meaning |
|---|---|
| Node | One file. The more files it connects to, the larger and brighter it is |
| Edge | An import or a function call between two files |
| Dashed edge | A connection inferred from the name alone |
| Outer nodes | Files that are not connected to any other file |

Zoom in to see more file names.

## Look inside a file

Click a file node to open its local graph, where the file expands into a large circle.

- **Inside the circle:** the functions defined in the file and the calls between them. Callers are on the left, and the functions they call are on the right
- **Around the circle:** the files connected to this one, with edges to the functions involved
- **Select a function:** only what calls it and what it calls stays highlighted

## Controls

| Action | Result |
|---|---|
| Click a file node | Opens its local graph |
| Click a function node | Highlights its connections |
| Double-click a node | Opens it in the editor |
| Double-click an empty area | Returns to the whole graph |

To find a file or function by name, select the search icon at the top right.

## Ask an agent

@demo TOUR 2

```
What does changing legFare affect?
Which tests should I run if I change fares.ts?
Trace the calls from the booking button to checkout.
```

The agent looks up the connections with `ergane graph` commands. See [ergane command](#/cli) for the full list.

> note: A connection marked `(추정)`, meaning inferred, may not be a real call.

## What is indexed

Ergane indexes a project when you open it and updates the index as files change. The index stays on your computer.

| Coverage | Files |
|---|---|
| Functions and calls | TypeScript, JavaScript, Python, Rust, Go, Java, Kotlin, Swift, C, C++, C#, PHP, Ruby, Scala, Dart, Lua, Objective-C, R, Solidity |
| Node only | Vue, Svelte, Astro, shell scripts, Terraform, files over 16 MiB, minified code |
| Not included | Files in `.gitignore` unless already committed to Git, hidden folders, **No folder** sessions |

## Settings

Turn off **Use code graph** in **Settings > Code graph** to stop indexing. This also disables the menu in the left panel and the agent commands.

Choose the shape and color of the nodes in **Settings > Appearance > Graph style**.

| Style | Nodes | Colored by folder |
|---|---|---|
| Mono (default) | Gray | No |
| Constellations | Hollow rings | No |
| Deep Space | Circles with a soft glow | Yes |
| Nord | Muted circles | Yes |
| Golden Lights | Gold circles with a soft glow | No |

=== git | Developer tools | Git and diffs
Review and commit changes. Leave a note on a diff and send it to a session to request changes.

@demo CARDS 2

## Commit changes

1. Select **Git** in the right panel.
2. Select **+** next to a file to stage it.
3. Enter a commit message and select **Commit**. Use the arrow next to it to choose **Commit & push** or **Commit & sync**.

Select the button next to the message box to ask the current session's agent for a commit message.

## Add a note to a line

1. Select a file in the Git panel to open its diff.
2. Select **+** next to a line number. To select several lines, hold [[Shift]] and select the last line.
3. Write a note, choose a session, and select **Send**.

The file path, line numbers, and code are sent with your note. You can send only to a running session.

## Switch branches

Select the branch name at the top of the Git panel. You cannot switch while the project has uncommitted changes or running sessions.

## Commit graph

**Graph** at the bottom of the panel shows branches and commit history. Select a commit to see the files it changed.

=== github | Developer tools | GitHub
Read, review, and merge pull requests and browse issues without leaving the app.

@demo CARDS 3

## Set up

Install the GitHub CLI and sign in.

```
brew install gh
gh auth login
```

## Pull requests

Select **GitHub** in the right panel. Pull requests are grouped into those waiting for your review, those you created, and all open ones. Select one to see its description, checks, comments, and changed files.

| Button | Action |
|---|---|
| Checkout | Switch to the pull request branch |
| Comment | Add a comment |
| Review | Comment, approve, or request changes |
| Merge pull request | Merge after confirmation, using the repository's default merge method |

You cannot merge while checks are failing or there are conflicts.

## Start from an issue

Under **Issues**, hover over an issue and select the start icon (Start working on issue). The new session screen opens with the issue number, title, and description filled in.

=== browser | Developer tools | Browser
Open web pages in the app, show agents what to change, or let them check the page themselves.

@demo HERO 4

## Open a browser tab

Select **+** in the tab bar, choose **Browser**, and enter an address. You can also enter the path of an HTML file in the project. Sign-ins are kept.

Open the more (⋯) menu and choose a mobile, tablet, 4:3, 16:10, or 16:9 size under **Viewport**.

## Click to request changes

1. Select the target icon to the right of the address bar.
2. Click the element you want to change.
3. Choose a session, describe the change, and press [[Enter]].

The element's selector, tag, text, and page address are sent with your message. Screenshots and computed styles are not.

## Let an agent use the browser

@demo CARDS 4

```
Open localhost:3000 and check that sign-up works.
```

The agent opens tabs, reads pages, clicks, and types. It does not take over your mouse or keyboard. A bar below the address bar shows what the agent is doing. Select **Stop agent control** to stop it right away.

> warn: Agents can use the sites you are signed in to. Take care on pages where actions are hard to undo, such as payments and account settings.

## HTML viewer

You can open HTML reports and mockups made by an agent the same way, and click elements to request changes. In VS Code, open an HTML file and select the viewer button at the top right of the editor.

=== mobile | Developer tools | Mobile screens
Show an iOS Simulator or Android Emulator next to your session.

@demo CARDS 5

## Requirements

| Device | Required software |
|---|---|
| iOS Simulator | Xcode on macOS |
| Android Emulator | Android SDK platform-tools |

## Open a screen

1. Select **+** in the tab bar and choose **Mobile**.
2. Select the device name at the top (**No device** at first) to choose a device. If it is off, it starts automatically.

Use the buttons at the top to restart, go home, or turn the device off.

> note: The device screen in the mobile tab is view-only. You cannot tap the screen or connect a physical device. Ask an agent to launch and operate your app through `simctl` or `adb`.

=== monitor | Developer tools | Monitor
Agents can chart the progress of long-running work.

@demo CARDS 6

## Use the monitor

```
Show the download progress on the monitor.
Show server memory usage and update it every 10 seconds.
```

Select **+** in the tab bar and choose **Monitor**. Drag cards to move them, or drag a corner to resize.

## Card types

Progress bars, text, donut charts, line charts, and bar charts.

## Automatic updates

Cards can update at intervals from one second to one hour, but only while the monitor tab is open. Cards are kept when you reopen the app.

=== ssh | Remote | SSH remote
Connect over SSH to Ergane on another computer and work with its projects.

@demo HERO 5

## Requirements

- Both computers have the same version of the Ergane desktop app.
- On the remote computer, enable SSH access. On macOS, turn on **System Settings > General > Sharing > Remote Login**.
- The account you use for SSH is logged in to the remote desktop. A display is not required.

## Connect

1. Select **+** next to **Projects** in the left panel and choose **Open on SSH host**.
2. Choose a host. The list comes from `~/.ssh/config`. Select **Add host** to add a new one.
3. Choose a folder to open.

Remote projects appear in the left panel with a monitor icon.

## Where things run

| Item | Runs on |
|---|---|
| Sessions, terminals, files, Git | The remote computer |
| Context, memory, usage | The remote computer |
| Browser tabs | This computer. `localhost` goes to the remote computer |

## If the connection drops

Ergane reconnects automatically. Remote sessions keep running in the meantime.

## Close a remote session tab

When you close a remote session's tab, choose **Close view only** to leave it running on the remote computer or **End session** to stop it.

## Manage hosts

Disconnect or remove hosts in **Settings > Remote hosts**. Sessions and history on the remote computer are not deleted.

=== vscode | Reference | VS Code extension
Use Ergane inside VS Code, Antigravity, or Cursor.

## Views

| Location | Contents |
|---|---|
| Sessions | Session list and usage |
| Context | Summary, conversations, and memory |
| Board | Character board, in the secondary side bar |

Sessions open as editor tabs, so you can use the IDE's own split view.

## Open a session

Select **+** in the Sessions panel or the Ergane icon at the top right of the editor, then choose a harness. To insert a file path, hold [[Shift]] and drop a file from the Explorer on the session.

## Commands

Type `Ergane` in the Command Palette.

| Command | Action |
|---|---|
| Ergane: New session with harness | Choose a harness and open a session |
| Ergane: Select session | Find and open a session |
| Ergane: Summarize context now | Summarize the context now |
| Ergane: Reset context | Reset the context. Memory is kept |
| Ergane: Open board | Open the character board |
| Ergane: Open in HTML viewer | Open the current HTML file in the viewer |
| Ergane: Open settings | Open `~/ergane/settings.json` |

## Extension settings

| Setting | Default | Description |
|---|---|---|
| `ergane.board.cardSize` | `medium` | Board card size: `small`, `medium`, or `large` |
| `ergane.session.confirmClose` | `true` | Ask before closing a session that is working |

Other settings are in `~/ergane/settings.json`, shared with the desktop app. See [Settings](#/settings).

=== settings | Reference | Settings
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

Set a tier for each model. [Orchestration](#/orchestration) and summaries use tiers to choose models. The same model can have a different tier in each harness.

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

Turn the [code graph](#/graph) on or off. The settings key is `codeGraph.enabled`, and it is on by default.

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

=== shortcuts | Reference | Keyboard shortcuts
Shortcuts for the desktop app. They cannot be changed.

## General

| macOS | Windows | Action |
|---|---|---|
| [[⌘]][[N]] | [[Ctrl]][[N]] | New session |
| [[⌘]][[K]] | [[Ctrl]][[K]] | Search |
| [[⇧]][[⌘]][[P]] | [[Ctrl]][[Shift]][[P]] | Command palette |
| [[⇧]][[⌘]][[G]] | [[Ctrl]][[Shift]][[G]] | Open by path |
| [[⌘]][[,]] | [[Ctrl]][[,]] | Settings |
| [[⌘]][[B]] | [[Ctrl]][[B]] | Toggle the left panel |

## Tabs

| macOS | Windows | Action |
|---|---|---|
| [[Ctrl]][[`]] | [[Ctrl]][[`]] | New terminal tab |
| [[⌘]][[W]] | [[Ctrl]][[W]] | Close tab |
| [[⇧]][[⌘]][[W]] | [[Ctrl]][[Shift]][[W]] | Close project tab |
| [[Ctrl]][[Tab]] | [[Ctrl]][[Tab]] | Next project tab |
| [[⇧]][[Ctrl]][[Tab]] | [[Ctrl]][[Shift]][[Tab]] | Previous project tab |
| [[⌘]][[\]] | [[Ctrl]][[\]] | Split the current tab |
| [[⌥]][[⌘]][[\]] | [[Ctrl]][[Alt]][[\]] | Open a project side by side |

## View and editing

| macOS | Windows | Action |
|---|---|---|
| [[⌘]][[=]] / [[⌘]][[-]] | [[Ctrl]][[=]] / [[Ctrl]][[-]] | Zoom in / out |
| [[⌘]][[0]] | [[Ctrl]][[0]] | Default zoom |
| [[⌘]][[S]] | [[Ctrl]][[S]] | Save file |
| [[⇧]][[Enter]] | [[⇧]][[Enter]] | New line in session input, run cell in a notebook |

## Windows terminal copy and paste

- Press [[Ctrl]][[C]] to copy selected text. Without a selection, it interrupts the running command.
- Press [[Ctrl]][[V]] or [[Ctrl]][[Shift]][[V]] to paste text. If the clipboard has no text, [[Ctrl]][[V]] is sent to the CLI.
- Right-click to copy a selection or paste when nothing is selected.


=== cli | Reference | ergane command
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

=== privacy | Reference | Data and privacy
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

=== troubleshooting | Reference | Troubleshooting
Common problems and how to fix them.

## A harness shows as 'Not installed'

Ergane could not find the CLI in your login shell. Check in a terminal:

```
which claude codex agy opencode hermes
```

On Windows PowerShell, use `Get-Command claude, codex, agy, opencode, hermes`.

If no path appears, install the CLI or check `PATH` in your shell profile. **Settings > Agents** shows the path Ergane found. OpenCode must be version 2 or later.

## A new session does not know about earlier work

- Check that you opened it in the same project folder. Each project has its own context.
- Conversations in terminal tabs or outside Ergane are not saved.
- Check that Hooks says 'Installed' in **Settings > Agents**. If not, select **Reinstall**.
- If Codex asks whether to trust the hooks, allow them.

## The summary does not update

Check that Summary harness is not **Off** in **Settings > Context**. Harnesses with no usage left are skipped until they reset. Recent conversations are saved even when summaries are paused.

## Usage does not appear

Usage is hidden for CLIs you are not signed in to. If your sign-in expired, run that CLI once. Usage is not available for OpenCode or Hermes.

## An agent cannot use a browser tab

- The session must be open in the desktop app.
- If you selected **Stop agent control** on a tab, select an element in that tab and send it to the session to allow it again.
- An agent cannot use a tab that another session is using.

## Cannot connect to an SSH host

| Problem | Fix |
|---|---|
| The Ergane desktop app is missing | Install the app on the remote computer |
| The app could not be launched | Log in to the desktop of the remote computer with the same account |
| The versions differ | Update the app on the computer named in the message |
| The host key changed | Verify the new host key fingerprint on the remote computer, then delete the old key from `~/.ssh/known_hosts` |

## Report a problem

Open a [GitHub issue](https://github.com/h-taek/Ergane/issues) with your app version and steps to reproduce. You can find the version and the log folder in **Settings > Diagnostics**.

> warn: Check the log for personal information and secrets before you attach it.
