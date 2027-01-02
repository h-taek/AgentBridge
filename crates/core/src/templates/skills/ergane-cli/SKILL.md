---
name: ergane-cli
description: >-
  Use when the user refers to earlier work or an earlier session ("아까 그거",
  "what we decided", "continue where we left off"), when looking for what was
  said in an earlier session ("이전 세션에서 뭐라고 했지", "what did we say
  last time"), when checking what was said in another session, tab or agent
  ("agy에서 뭐라고 했어", "코덱스 쪽 확인해"), when starting a task in a
  project not seen this session, when the answer turns on how this user works
  (style, tooling, workflow, conventions) or on this repository's own rules,
  when the user states something durable worth remembering, when you are
  about to save, change or delete a memory, when the user asks to run work in
  another agent session ("서브에이전트 띄워", "run this in codex", "get a
  second opinion from another model", "run these in parallel") or asks about
  subagents already started ("서브 끝났어?", "보고 읽어줘"), when another
  skill tells you to start a subagent or to run claude, codex, agy, opencode or hermes, when the
  user asks you to open, check or operate a web page in the Ergane
  desktop app's browser ("브라우저 탭에서 확인해", "open it in the browser and
  click through"), when you need what calls a function or what a change would
  affect ("이거 고치면 어디가 영향받아"), when progress, a status or a chart
  should stay in view on the monitor tab while you work ("진행 상황 보여줘"), or
  when a context or memory command fails and the wiring may be broken.
---

# Ergane

Ergane keeps working context across sessions and across coding agents.
None of it is in your prompt. If you do not run a command, you do not have it.

Every command goes after the run command in your Ergane instructions.

The environment identifies the session — do not pass paths or ids.

## Detail files

Read the file for a job before you do it. This page does not have those
commands' arguments or rules.

| Before you | Read |
| --- | --- |
| start, check, read or close a subagent (`agent ...`) | `references/subagents.md` |
| save, change or delete a memory (`memory add`, `update`, `delete`) | `references/memory.md` |
| open or operate a web page (`browser ...`) | `references/browser.md` |
| ask what calls something or what a change reaches (`graph ...`) | `references/graph.md` |
| put progress or a chart on the monitor tab (`monitor ...`) | `references/monitor.md` |

## When to run what

Look by default. Skip only these three:

- Questions needing no fact from outside this conversation, like the current
  time or date
- A one-line translation, a wording fix, a one-line shell command, plain
  reformatting
- Questions fully answered by what was already said in this conversation

When the user tells you to check the conversation record, run the command
first. Do not answer from a guess, do not work around it, do not ask back which
one to look at. Looking once at the start of a turn is not the rule either: if
the same error keeps coming back mid-task, or the direction feels wrong, look
again then.

Run these when the condition holds, not "if it seems useful":

- **Starting work on this project this session** — `context`
- **The user refers to something from before** ("아까 그거", "what we decided",
  "continue where we left off") — `turns --last 5`
- **Looking for what was said in an earlier session** ("이전 세션에서 뭐라고
  했지", "what did we say last time") — `turns --last <N>`, with N generous
- **Checking what was said in another session, tab or agent** ("agy에서 뭐라고
  했어", "코덱스 쪽 확인해") — `turns --last <N>`, with N generous
- **A question about a past decision's rationale, or how this user wants things
  done** (style, tooling, workflow, conventions) — find the entries in the
  memory index and `memory read <name>` them
- **A question about this repository's own rules or history** —
  `memory project`

The memory index files are named in the `Ergane` section of your
instructions; read them with your file tool. Pick entries by name and
description, then `memory read` them. For a word that appears only inside
bodies, search the memory folder with your own file search. A memory is what
was true when it was written: if it names a file, function or flag, check that
it still exists before you rely on it.

When a fact comes from long-term memory and you did not verify it this turn,
say so. It is a record from an earlier time — do not state it as though it is
still true today.

<!-- if windows -->
## Passing text

PowerShell drops double quotes and empty values from arguments. When a text
has a double quote or ends with a backslash, write it to a UTF-8 file in your
temporary folder and pass the path instead: `--prompt-file` for `--prompt`,
`--body-file` for `--body`, `--json-file` for `--json`, `--cmd-file` for
`--cmd`. Ergane reads the file and uses its text as if you had typed it, so a
sub still gets the instruction itself and not a path. Other options, such as
`--title` and `--description`, have no file form: leave double quotes out of
them. Run the command by itself, without a pipe or a leading `&`.

<!-- end -->
## Commands

Each line is the part after the run command.

    context                       compacted state of the current project
    turns --last 5                raw recent conversation
    memory read <name>            one memory in full, body included
    memory global [--full]        memories that hold across projects
    memory project [--full]       memories of this repository
<!-- if coordinator -->
    session pin                   keep this session at the top of the list and
                                  its tab open — only when the
                                  `ergane-coordinator` skill says so
<!-- end -->
    session new [--harness claude|codex|agy|opencode|hermes] [--args "..."]
                                  open a new main session tab — only when the
                                  user asks for a new main session
    status                        whether the wiring is alive, when a command
                                  fails

`session new` opens a separate main session with no tie to this one. For work
you hand off and review, use `agent start`.

## What `turns` and `context` hold

Every conversation in this project lands in one place — not just the window
you are in, but other tabs, other CLIs (claude, codex, agy, opencode, hermes) and earlier
sessions, in time order. `turns` is that raw record, each turn labeled with
the CLI it came from; it holds conversations you have never seen, so it is not
you re-reading your own context. `context` is the compacted working state (the
IR) built from it. The IR is compacted in batches, so it never holds the last
few turns — that is not staleness. `context` says how many turns came after
it; read those with `turns`.

`turns` and `agent read` are not the same. `turns` is every conversation in
this project; `agent read <name>` is one subagent you started. When the user
says to check the session conversation, that is `turns`.

## Outside Ergane

In a session Ergane did not open they print nothing and exit 0. Expected,
not an error.

<!-- @ergane-skill-version <SKILL_VERSION> -->
