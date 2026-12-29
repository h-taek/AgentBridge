# Changelog

This project follows the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) 1.1.0 format and uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

<p align="center"><a href="https://github.com/h-taek/Ergane/blob/main/apps/extension/CHANGELOG.ko.md">한국어</a></p>

## [0.13.0] — 2026-12-16

### Added

- **OpenCode support.** Added the OpenCode harness.
- **Hermes support.** Added the Hermes harness.
- **Code graph.** Ergane analyzes your project's code and stores its files, functions, and calls as a graph. Agents can query the graph with the `ergane graph` command.
- **Sessions shared with the desktop app.** The same session can be open in the IDE and the desktop app at once. It keeps running when you close it in one of them.
- **Reopening stopped subagents.** Send instructions to a subagent whose tab you closed, and its session reopens and continues the work.
- **Per-session launch arguments.** When an agent starts a subagent or a new session, it can set CLI arguments for that session alone.
- **Sessions without a folder.** Without a project folder, a session runs in `~/ergane/scratchpad`.
- **Choosing the summary model.** You can set the model tier (`smart`, `standard`, or `light`) used for work summaries.
- **Model tiers per harness.** You can give the same model a different tier depending on which harness runs it.
- **`ergane-guide` skill.** Ask an agent how to use Ergane, and it answers from the docs.
- **Failed turns.** Sessions stopped by a usage limit or an API error show as failed in the session list and on the Character board.
- **What's new after an update.** The first time you open Ergane after an update, it shows what's new once.
- **Coordinator (experimental).** A main session hands a project's tasks out to subagents and manages them. It is off by default, and you can turn it on in settings.

### Changed

- **AgentBridge is now Ergane.** On first start, sessions, records, memory, and settings move from `~/agentbridge` to `~/ergane`. The command is now `ergane`.
- **Settings file.** Settings live in `~/ergane/settings.json`, and you can open the file with **Ergane: Open settings**. Values already set in the IDE move over on first start.
- **The core process.** A single core process handles sessions, records, and memory, instead of each window on its own. It stops shortly after the last window closes.
- **Where session tabs open.** Session tabs open together in one editor group instead of splitting into a group per tab. When there is none yet, a new group opens on the right and is locked.
- **Deleting sessions.** Deleting a session in Ergane also removes the conversation from the agent's resume list.
- **Dropped file paths.** Files inside the working folder are inserted as short paths relative to it instead of absolute paths.
- **Default subagent effort.** Subagents started without an effort level run at high.
- **Summaries and usage limits.** Ergane does not try to summarize with a CLI that has reached its usage limit. With `refine.policy` set to `priority`, the next CLI with usage left takes over.

### Fixed

- **Display language.** Some notices and errors appeared only in English, whatever the IDE's display language.
- **Conversations after `/clear`.** After `/clear` in Claude Code, the conversation was no longer recorded.
- **Folder trust question.** Claude Code asked in every new session whether to add the Ergane data folder.
- **Leftover summary conversations.** Background summaries piled up in Claude Code's conversation list and sometimes ran over the time limit.
- **Antigravity usage.** Remaining usage did not show with recent versions of the Antigravity CLI.
- **Paths with spaces.** Shift-dropped paths with spaces were not quoted.
- **Agent settings files.** Rewriting an agent's settings file did not keep the file's permissions or symbolic links.

### Removed

- **Ergane options in IDE settings.** Background work, turn record, snapshot, and launch argument options moved to the settings file. Card size and close confirmation stay in IDE settings.

## [0.12.2] — 2026-12-15

### Fixed

- **HTML that would not open.** HTML files opened from some folders did not show in the viewer.

## [0.12.1] — 2026-12-15

### Fixed

- **Piled-up conversation records.** Conversation records sometimes stopped being summarized and kept piling up.
- **Subagents closed late.** Subagents with nothing left to do were kept open until the rest of their step finished.

## [0.12.0] — 2026-12-14

### Added

- **One memory for every agent.** Claude Code, Codex, and Antigravity use AgentBridge memory instead of their own memory features.
- **Session names in sync.** The name each agent gives a session is shown as is, and a name changed in AgentBridge is applied in the agent too.
- **Deleting memories.** Agents delete memories that are outdated or no longer hold.
- **Subagent names.** The agent that starts a subagent gives it a name that tells you what it is working on.

### Fixed

- **Finished subagents left open.** Subagents that had finished were not always closed.

### Removed

- **Memory approval queue.** The step of approving or dismissing memory proposals is gone.
- **Memory search command.** `memory search` is gone. Memories are found through the index.
- **Session names made by AgentBridge.** Each agent names its own sessions.

## [0.11.0] — 2026-12-05

### Added

- **Orchestration.** When you hand work to subagents, the agent splits it up, picks a model suited to each part, and has each step reviewed, by a different model when one is available. It reports briefly at each stage, asks you before any decision that changes behavior you set, reports the decisions it made for you at the end, and keeps its place even after its context is compacted.
- **Model table and tiers.** `agent models` shows each harness's remaining usage alongside each model's performance indexes and price, which the agent fills in. Give each model a tier, and the agent picks within those tiers.
- **Character board.** The right sidebar shows the sessions of every open window as pixel-character cards. The character's motion tells you each session's state, and clicking a card takes you to that window and tab. Recently closed main sessions stay on the board so you can reopen them right away. You can hide cards, rename in place, and choose the card size.

### Changed

- **Tab placement.** New tabs tile the editor area and share an existing pane when space runs out. Keyboard focus stays where it was when a subagent opens.
- **Subagent command timeouts.** A timed-out command now tells you whether it never ran or may have run.
- **Skill layout.** The AgentBridge skill is split into command usage (`agentbridge-cli`) and running subagents (`agentbridge-orchestration`).
- **Subagents stay one level deep.** Subagents no longer use the harness's built-in subagent tool. When they need more hands, the main session decides.
- **Long-term memory upkeep.** Subagent evaluations are kept in one entry instead of one per model, and two pending edits to the same entry no longer erase each other.

### Fixed

- **State of a reopened session.** A session closed mid-turn no longer shows as working when you reopen it.

## [0.10.3] — 2026-11-27

### Fixed

- **Usage tokens shown incorrectly.** Fixed usage not appearing depending on each provider's plan.

## [0.10.2] — 2026-11-26

### Fixed

- **Built-in subagent tools blocked.** A subagent's instructions were interpreted as banning the harness's built-in subagent tools entirely. The intent was only to keep a subagent from calling AgentBridge's subagent tool.

## [0.10.1] — 2026-11-24

### Changed

- **Stricter long-term memory recording criteria.** General knowledge a model already has is not recorded, even when it comes up repeatedly. The only exception is what you asked the agent to remember or set as a rule.
- **Shorter per-turn instructions.** The hook injected every turn keeps only the decision criteria. Procedures and the full command list live in the `agentbridge` skill, which the agent reads when it needs them.

## [0.10.0] — 2026-11-23

### Added

- **Harness launch arguments.** Set the arguments each harness gets when its tab opens with `agentbridge.launchArgs.<harness>` (for example remote control, `--remote-control`). Arguments AgentBridge decides itself are left out, and you are notified.
- **Opening a new main session.** On request, the agent opens a new main session tab that is not tied to the current conversation.
- **Long-term memory cleanup skill.** Call `agentbridge-memory-cleanup` and the agent shows a plan to clean up duplicate or outdated memories, and applies only what you approve.

### Changed

- **No subagents from subagents.** A subagent does not start another subagent or a new session.
- **Subagent instruction delivery.** Instructions reach a subagent directly in the prompt rather than as a file path. Some models refused instructions less often as a result.
- **Long-term memory proposal criteria.** The agent no longer proposes general principles a model already knows, and focuses on your own rules and ways of working and on information specific to the project. The cleanup skill cleans up by the same criteria.
- **Repository paths in project knowledge folders.** Each project knowledge folder records the repository paths that use it (`workspaces.json`).

### Removed

- **`index.md` in the memory folder.** It is no longer created. An existing file is left in place.

## [0.9.0] — 2026-11-21

### Added

- **Subagent model and effort.** You can set the model and effort a subagent runs on. The available values come from what each CLI currently offers, and a model or pairing it does not support is refused before the subagent starts.
- **Model choice from past results.** After reviewing a subagent's work, the agent can propose a long-term memory entry evaluating how that model and effort performed. When a subagent is started without a model, the agent picks one from those entries if any apply.
- **Subagent's current terminal screen.** When a subagent stops without replying or is still working, the main agent reads that subagent's current terminal screen directly instead of relying on the record.
- **Pinned memory.** Pin an entry in the Long-term Memory panel, and it is included in the first turn of every new session. Pinned entries appear at the top of the panel.
- **Editing memory.** Double-click an entry to open its file. Changes made outside the panel are picked up right away.
- **Withdrawing long-term memory proposals.** An agent can withdraw a memory proposal it made by mistake, and the pending count updates with it.
- **Moved and renamed project folders.** Rename a project folder or move it within the same disk, and its sessions, records, and project memory are kept when you open it again.

### Changed

- **Memory scope.** The default that saved a proposal to user scope when no scope was given is gone. The agent now states user or repository scope for every memory proposal.
- **Waiting for subagents.** When an answer depends on a subagent's result, the agent checks the result before ending its turn. The exception is when you have told it not to wait.
- **Reading earlier turns.** Agents can read further back into the conversation record. The working summary states how many recent turns it does not include yet, so agents can tell how current it is.
- **Terminal replay cleanup.** Terminal replay records unchanged for seven days or more are removed at startup.

### Fixed

- **Reopened subagents losing their folder and record.** Reopening a subagent detached it from its parent, ran it in the main project folder, and saved its turns to the main record. It now restores its parent, model, effort, and worktree.
- **Antigravity quota missing with agy 1.5.** When agy stored its login in a file instead of the keychain, the Antigravity quota icon did not appear. Both locations are checked now.

## [0.8.3] — 2026-11-01

### Added

- **HTML viewer navigation.** Back, forward, and reload buttons in the bottom bar let you follow links inside a mockup to other pages and come back.
- **HTML viewer zoom.** The `− 100% +` controls on the right side of the bottom bar scale the view down and up like browser zoom.

### Changed

- **HTML viewer tab title and source view.** The tab title follows the file name of the page you are currently viewing. The view source button opens the source of the page you are currently viewing.

### Fixed

- **Element feedback path on linked pages.** Selecting and sending an element on a page reached via a link sent the path of the initially opened file along with it.
- **Edits on a linked page returning to the initial file.** When the file of a page reached via a link changed, the viewer returned to the initially opened file.

## [0.8.2] — 2026-10-17

### Fixed

- **Antigravity quota missing.** After a change on Antigravity's side, the Antigravity icon under the Sessions header stopped showing its remaining quota. The 5-hour and weekly quota show again.

## [0.8.1] — 2026-10-12

### Changed

- **HTML viewer agent mode.** Shift-click passes a normal click to the page, so you can open menus or follow links without leaving the mode. Esc backs out one step at a time — session picker, inline panel, then the mode. File changes are applied when you leave the mode.
- **Closing a working session.** The dialog now has Close and Cancel. Cancel reopens the tab where it was, at the same width. The "Close and stop asking" button and its command are replaced by the `agentbridge.session.confirmClose` setting.
- **Long-term memory recording.** Agents record into AgentBridge instead of their harness's own memory, and only what will still matter in later tasks. Most of it now goes to project knowledge.

### Fixed

- **Cancel closing the session.** Cancel in the close dialog ended the session.

## [0.8.0] — 2026-09-14

### Added

- **HTML viewer.** A button in the editor tab title bar switches an HTML file in the workspace between the source and the viewer. The view re-renders automatically when you edit the file, and it targets local HTML files rather than running development servers.
- **HTML element feedback.** The agent mode toggle at the bottom turns it on. Hovering over an element on the page shows an overlay; click to capture the element, attach a note, and send it to the session you want. You pick that session inside the viewer.

### Fixed

- **Pending memory proposal badge lingering.** When pending long-term memory proposals were cleared, the numeric badge on the activity bar icon remained visible on screen. The badge now disappears when proposals reach zero.

## [0.7.0] — 2026-09-10

### Added

- **Subscription quota display.** The remaining subscription quota for Claude, Codex and Antigravity shows as icons under the Sessions header. The icons show the 5-hour window, while the tooltip gives the weekly remaining quota and the reset time. They refresh every five minutes, and the refresh button on the Sessions header re-reads them immediately.

### Fixed

- **Long-term memory omitted from conversation.** In 0.6.0, the hook only carried a list of conditions for when to query memory, so if nothing matched those conditions, the agent never called long-term memory at all. The hook now matches user input against long-term memory each turn as a query and carries the titles of matching entries into that turn, while the agent fetches only the bodies it needs. Recording no longer waits for conditions either, instructing the agent every five turns.

## [0.6.0] — 2026-09-07

### Added

- **Subagents.** The agent you are talking to can launch subagents from inside a session. Each opens in its own editor tab and is nested under the parent session in the sidebar tree. The main agent sends follow-up instructions to a subagent, reads its work record, and reports the result back to you.
- **Subagent worktree isolation.** A subagent can run in its own git worktree instead of your working folder. While it runs, that worktree appears in the built-in source control view as a separate repository, so you watch the changes accumulate. When it finishes, the main agent applies the changes to the original in one go — and if a conflict comes up, it stops without touching the original at all.
- **Agent command-line tool.** A global CLI (`agentbridge`) and its skills let an agent look up and search the session summary, recent raw turns, and long-term memory on its own. When an agent learns something durable during a conversation it leaves a proposal directly, and the terminal also gets `status` and `uninstall`.
- **Project knowledge.** Long-term memory is now split into user knowledge and project knowledge. Facts about you — your role, how you work — are shared across every project, while repository-specific rules and conventions stay with that project. You switch between the two at the top of the Context panel.
- **Raw turn view.** A Turns tab in the Context panel shows the raw turns a summary was built from. Long user messages and tool calls collapse into single rows so the list stays scannable, and you click an item to expand it. Previous snapshots come as a collapsible list too.
- **Session status indicators.** Each row in the sidebar session tree shows that session's state as an icon — working, finished but not yet seen, unknown. You can tell whether background work or a subagent has finished without opening every tab.
- **Turning off the close confirmation.** The dialog that appears when you close a working session tab now offers "close and stop asking". It applies per repository, and you can turn it back on from the command palette (`AgentBridge: Ask Again Before Closing a Working Session`).

### Changed

- **Project folder integrity.** No settings or attachment files are created inside your project folder any more. CLI hooks moved to your global agent settings, attachments are kept in `~/agentbridge/attachments/`, and the automatic `.gitignore` edit is gone.
- **New storage location.** Storage moved from `~/.agentbridge/` to `~/agentbridge/`, and workspace folders are named after the project folder plus a path hash instead of an opaque identifier. Existing long-term memory is copied to the new location on first run.
- **Context injection reworked.** Instead of injecting a copy of your memory and the whole conversation into every prompt, the hook now carries only a short instruction and the agent looks up the context it needs. Injection dropped from about 8.9KB to around 1.2KB, so recent turns are no longer pushed out of the input limit.
- **Automatic session naming.** New sessions used to be named by truncating the first prompt. A model now writes a short title based on the conversation.
- **When memory proposals appear.** The background job that periodically scanned conversations for memory candidates is gone. The agent you are talking to leaves a proposal the moment it recognizes something worth keeping.
- **Background model policy.** The default for the background CLI policy (`agentbridge.refine.policy`) is now `active`. Rather than always preferring the first CLI (`agy`), it uses the CLI of the main session you are working in.
- **Sidebar panel renamed.** The panel that holds the running summary and the raw turn record is now called `Context` instead of `Memory`.
- **Context panel UI cleanup.** The list layout and collapse behavior were tidied up.

### Fixed

- **Context missing behind macOS symlinks.** On macOS, when the repository or working path went through a symlink (`/var` and friends), the path mismatch dropped context injection entirely.
- **Antigravity turns split in two.** In Antigravity sessions, a single turn that ended without a tool call was recorded as two separate turns.
- **Session identifiers crossing over.** With several sessions of the same model open in one project, one session could reference another's conversation identifier and mix up the turn records.
- **Shift-drag path insertion dropped.** When dropping a file on the chat, releasing Shift just before the mouse button made the path insertion silently do nothing.
- **Background work halted by control characters.** When a NUL or another control character got into a tool argument or conversation body, the process failed to spawn and background summarization stalled permanently while turns kept piling up.

### Removed

- **The desktop app.** The standalone desktop application is discontinued; the IDE extension is now the only build. The desktop source is preserved on the `archive/desktop` branch.
- **Automatic memory extraction setting.** The setting that analyzed conversations in the background to extract memory candidates is gone. The agent in the conversation proposes them directly now.
- **The setting that kept Claude out of background work.** `agentbridge.refine.useClaude` is removed. Headless `claude -p` bills your regular subscription again, so Claude is used like any other CLI according to the policy.

## [0.5.2] — 2026-07-18

### Fixed

- Codex sessions now handle Codex's new collapsible hook-context display. AgentBridge's injected context appears as only a marker line, so its content no longer shows in the chat terminal, and the older display filter that could occasionally cut output short has been removed.

## [0.5.1] — 2026-06-28

### Changed

- Chat editor tabs now cap their displayed title at 11 characters and add an ellipsis when needed, so long session names no longer stretch the VS Code tab bar. The stored session name and sidebar label are unchanged.
- Automatically generated session names are shorter — new sessions named from the first message now use a 20-character title, keeping long first prompts from taking over session labels.

## [0.5.0] — 2026-06-26

### Added

- New chat sessions are named automatically from your first message — the tab and sidebar now show a short title taken from what you first typed, instead of just the model name. You can still rename a session at any time, and auto-naming never overwrites a name you set.
- The Long-term memory view now shows a badge with the number of pending suggestions on its activity-bar icon, so you can tell there's something to review without opening it.

### Changed

- Chat tabs now use each agent's official brand logo as the tab icon (replacing the old bitmap capture), and reopening a named session shows that name in the tab title instead of just the model name — matching the sidebar. The chat header was refreshed too: a brand-coloured model badge and cleaner line icons.
- While a chat is starting up, the panel now shows a branded loading screen with the agent's logo, following your VS Code colour theme.
- Long-term memory now matches your prompts more precisely: common Korean function words (such as 어떻게 or 방법) no longer pull in unrelated notes, and newly proposed memories now carry bilingual (Korean/English) search keywords so they're still found when you later ask in different words.

### Fixed

- Running several sessions of the same agent in one folder (for example two Codex sessions), or reopening a session, now reliably continues the correct conversation — previously a session could occasionally get mixed up with another or start fresh instead of resuming.
- Long conversations no longer drop the most recent turns from the context AgentBridge injects each turn — when that block exceeded the CLI hook's size limit it was truncated from the bottom, so the newest (most relevant) turns could go missing unpredictably. The block is now ordered newest-first and trimmed from the oldest, so recent context always survives.
- Fixed a glitch in Codex sessions where AgentBridge's internal context could leak onto the screen or cut terminal output short — the injected context is now always collapsed to a single hidden line, and its marker text appearing in the conversation no longer breaks the display.
- Opening a new chat while the editor is split now joins the existing AgentBridge chat group instead of landing in the wrong editor group.
- Renaming a session now updates its open tab title immediately, instead of only after you close and reopen the tab.

## [0.4.0] — 2026-06-17

### Added

- Long-term memory — AgentBridge now keeps a profile of durable knowledge that carries across projects (your role, your conventions, the repos and domains you work in). It automatically proposes things worth remembering from your conversations; you approve or dismiss each in the new "Long-term memory" sidebar view, and approved notes are surfaced into relevant prompts automatically. Open the profile folder to edit notes as plain Markdown. Auto-suggestion can be turned off in settings if you'd rather it not spend background CLI usage.

### Fixed

- Sessions restore correctly after restarting the IDE — with Codex or Antigravity chats open, restarting the IDE could reopen them as empty new sessions instead of resuming your previous conversation (closing and reopening the tab worked around it). Restored sessions now resume reliably.
- Sidebar no longer briefly shows duplicate sessions on restart — during restart the session list could momentarily appear doubled before settling back. The list now updates cleanly.
- Session hover tooltip no longer shows a misleading "Turns: 0" — the session list's hover tooltip always read "Turns: 0" because per-session turn counts are no longer kept in the session data. The inaccurate line was removed.
- Background memory refinement could get permanently stuck after updating the Antigravity CLI — refinement rebuilds its isolated environment when the CLI changes, but read-only files the CLI left behind (a Go module cache) blocked the rebuild, so memory stopped updating until the environment was cleared by hand. The rebuild now clears read-only files first and recovers on its own.

## [0.3.0] — 2026-06-11

### Added

- English UI — the extension's interface is now available in English and follows the IDE's display language (English or Korean).
- Toggle Claude for background refinement — a new setting (`agentbridge.refine.useClaude`) controls whether memory refinement may use Claude. Claude's headless refine (`claude -p`) consumes separate API credits rather than your subscription, so turn it off to keep refinement on the other CLIs (or skip it) and avoid unexpected charges. On by default (unchanged behavior); interactive Claude sessions are unaffected.

### Fixed

- Codex and Antigravity sessions resume reliably even after a delay — if you opened a session and didn't send your first message for a while, the session could later fail to resume (a brand-new session opened instead) and that first input could be lost. The session is now tracked for as long as the chat is open, so it resumes correctly no matter when you send the first message.

## [0.2.1] — 2026-06-11

### Changed

- Apple Silicon only — the extension is published for Apple Silicon (arm64) Macs only.
- Less aggressive memory compaction — the size threshold for compaction was too low, so conversation turns were being summarized (compacted) almost every turn. The threshold and the per-turn detail caps were raised so that a normal turn is now preserved nearly in full, and your conversation history keeps much more detail before any compaction kicks in.
- Hardened IR isolation — IR (memory) refinement for agy and codex now runs only in an isolated environment. If that environment can't be prepared, the refinement is skipped instead of falling back to a non-isolated run, so it never leaves stray files in your real CLI config directories.

### Fixed

- Duplicate context on a session's first turn — on the very first message of a session, the working memory was being injected twice, because the CLI hook registered both a session-start event and a per-prompt event. The session-start registration was removed (the per-prompt hook already injects it and keeps it fresh on every turn), and leftover managed hook entries from older versions are now cleaned up.
- Refine could stay blocked after an abnormal exit — if the app crashed or was replaced mid-refine, a leftover lock could block further memory refining for up to 5 minutes. It now recovers immediately when the process that held the lock is gone.
- Background refinement could interrupt session resume on macOS — on macOS, background memory refinement could occasionally prevent an in-progress session from resuming, sometimes starting a new conversation instead. Sessions now continue more reliably.

## [0.2.0] — 2026-06-08

### Added

- Automatic editor group lock for the chat panel — when the chat panel opens, the editor group it belongs to is automatically locked, so files opened from the explorer no longer cover the chat view and always open in the code area instead. If you don't want the lock, click the group's lock icon to release it; a released group is never locked again.
- CLI usage (quota) memory — when a CLI hits its usage limit during refine, this is remembered so the next refine skips that CLI and uses a different one.

### Changed

- Unified (shared) memory store — opening the same project folder from either the IDE extension or the Desktop app shares the same working memory (refined memory and conversation history). The CLI hook also uses a helper in a shared location, so the two apps' settings no longer overwrite each other.
- The Desktop app, extension, and shared core have been unified into a single repository ([h-taek/AgentBridge](https://github.com/h-taek/AgentBridge)). The extension's features and usage remain the same.
- Unified session data storage structure — workspace/session information that used to be split across two files is now consolidated into one. Existing data is automatically migrated to the new structure on first read, so no manual action is needed.
- Improved conversation history accuracy — conversation history is now built by directly reading the transcript each AI CLI leaves behind, removing the limitations of the previous screen-scraping-and-guessing approach (answers left empty or conversations cut off mid-way being dropped). It records only when an answer has fully completed, and conversations interrupted partway still preserve whatever progress was made.

### Fixed

- Restored Antigravity conversation continuation — a recent Antigravity CLI update changed how conversations are saved, which broke continuing a previous conversation when reopening a tab; this is now fixed. Also fixed temporary conversation files not being cleaned up after refine. It works the same on pre-change versions of the Antigravity CLI.
- Prevented data duplication on refine failure — fixed an issue where, if the history update failed during refine, the same content could be left duplicated in both the memory archive and the conversation history.
- Resolved Antigravity refine temporary data buildup — fixed an issue where temporary directories and Antigravity conversation history piled up without being cleaned on every refine.
- Mitigated broken fragments accumulating over past output when the chat view re-rendered excessively during panel resizing — it now re-renders only once when resizing finishes. Note: past output not fitting the new width after a resize is a structural limitation common to all terminals; closing and reopening the tab re-renders it at the current width.

## [0.1.6] — 2026-05-24

### Changed
- Synced the package lock file's metadata with the current release information. No dependency changes.

### Fixed
- Fixed the screen freezing immediately after hook context injection in codex sessions (stabilized PTY output filter matching)
- Shortened the context-blocking safety net (watchdog) timeout (5s → 1s) — reduces freeze time even in extreme match-failure cases
- Fixed some characters being incorrectly displayed with a different glyph after chat output accumulated (applied an upstream terminal renderer patch)
- Fixed the Memory refinement fallback notification asserting "CLI not installed" regardless of the actual reason (not installed / quota / response parsing failure) — changed to report each reason accurately

### Removed
- Removed unused internal code and static-analysis configuration. No runtime behavior changes.

## [0.1.5] — 2026-05-24

### Changed
- README rewrite (no runtime behavior changes)

## [0.1.4] — 2026-05-24

### Added
- Shift+Enter multi-line input (safe even during Korean IME composition)
- Automatic restore of the most recent chat tab on IDE restart (conversation continues via `--resume`)
- Chat terminal ANSI colors follow the IDE color theme and update live when the theme switches
- Setting `agentbridge.memory.maxArchiveSnapshots` — user-configurable number of IR snapshots to retain (default 15)

### Changed
- The chat panel is placed to the right of the active editor — if a split already exists, it accumulates as a tab in the rightmost column
- Fixed item count (3) and duplicate prevention in the Refine priority setting — "Add Item" is disabled in the settings UI, preventing the same model from being tried twice
- Accumulated IR snapshots are automatically pruned oldest-first when they exceed the limit (`maxArchiveSnapshots`)
- Reorganized the Memory panel layout

### Fixed
- Fixed the sidebar being forcibly switched to AgentBridge when clicking a chat tab while using another sidebar (Explorer, etc.)

## [0.1.3] — 2026-05-23

### Changed
- README rewrite and deployment metadata cleanup (no runtime behavior changes)

## [0.1.2] — 2026-05-23

### Fixed
- PTY stability issue where hook context handling froze in some CLIs' TUI rendering environments

## [0.1.1] — 2026-05-23

### Changed
- README rewrite, marketplace metadata enhancements, packaging artifact cleanup (no runtime behavior changes)

## [0.1.0] — 2026-05-23

First public release (Open VSX). The core behavior of the original [AgentBridge_App](https://github.com/h-taek/AgentBridge_App) was ported to fit the IDE extension environment — see [features reduced relative to the original](README.md#원본-대비-축약된-기능).
