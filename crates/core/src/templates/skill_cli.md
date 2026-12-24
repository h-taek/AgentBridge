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
  skill tells you to start a subagent or to run claude, codex, agy or opencode, when the
  user asks you to open, check or operate a web page in the Ergane
  desktop app's browser ("브라우저 탭에서 확인해", "open it in the browser and
  click through"), or when a context or memory command fails and the wiring
  may be broken.
---

# Ergane

Ergane keeps working context across sessions and across coding agents.
None of it is in your prompt. If you do not run a command, you do not have it.

Every command is:

    <run> <command>

The environment identifies the session — do not pass paths or ids.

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

## Commands

Each line is the part after the run command.

    context                       compacted state of the current project
    turns --last 5                raw recent conversation
    memory read <name>            one memory in full, body included
    memory global [--full]        memories that hold across projects
    memory project [--full]       memories of this repository
    memory add --scope global|project --type <t> \
        --name "..." --description "..." --body "..."
    memory update <name> [--type] [--name] [--description] [--body]
    memory delete <name>
    session new [--harness claude|codex|agy|opencode]
                                  open a new main session tab — only when the
                                  user asks for a new main session
    status                        whether the wiring is alive, when a command
                                  fails
    monitor set <key> --json '<item>'
                                  put or replace an item on this workspace's
                                  monitor tab (desktop app)
    monitor watch <key> --every <seconds> --cmd '<command>'
                                  keep an item updated: the command prints the
                                  item JSON, and Ergane runs it again every
                                  <seconds> while the monitor tab is open
    monitor remove <key>          take an item off
    monitor list                  the items now on it
    browser <action> ...          open, read and operate a browser tab in the
                                  desktop app — see Browser below

Types: user, feedback, project, reference.

### Monitor items

Use the monitor when the user wants to watch something change while you work
— a download, a long job, a remote server's load — or when a chart would make
your answer clearer. `<key>` is lowercase letters, digits and hyphens, up to
40; the same key replaces the item. `<item>` is JSON with `kind` and `title`:

    progress  "value", "max", optional "label", "color"
    text      "text"
    donut     "slices": [{"label", "value", optional "color"}]
    line      "series": [{"label", "points": [[x, y]], optional "color"}], optional "xLabel", "yLabel"
    bar       "bars": [{"label", "value", optional "color"}], optional "unit"

A color is `#rgb` or `#rrggbb`. Change an item once by running `monitor set`
again with the same key. For a value that keeps changing, use `monitor watch`
with a command that prints the item JSON — never start your own loop or
background process for it: Ergane stops a watch when the tab or the app
closes, and nothing stops a loop you start. Remove an item when it is no longer
useful.

### Browser

In the Ergane desktop app you can open browser tabs and read and operate
them yourself — check a page you are building, reproduce a bug, fill a form.
It works only while this session is open in the desktop app; elsewhere the
command says where you are running and refuses. The user sees these tabs and
may use them too. Sign-ins there are the user's: do not sign out or change an
account beyond what the task needs.

Start with `browser tabs`: it lists this workspace's browser tabs and says who
opened each. Work in a tab this session opened, moving it with `browser go`,
and open a new one only when there is none or you need two pages at once. Use a
tab the user or another session opened only when the user asks you to, or hands
it to you by picking an element on it (the prompt then carries
`참조: <tab> <ref>`). When you are done, close the tabs you opened, unless the
user asked to see the page or to keep it.

    browser open [<url>]          new tab; prints its id, such as t3
    browser tabs                  this workspace's tabs and who opened them
    browser close <tab>
    browser go <tab> <url|back|forward> [--force]
    browser read <tab> [--interactive] [--ref ref_N] [--depth N]
                                  accessibility tree; elements get ref_N
    browser text <tab>            the page as plain text
    browser find <tab> "<words>"  elements whose name or role share the words
    browser shot <tab> [--region x0,y0,x1,y1] [--scale s]
                                  saves a PNG and prints its path; read it
                                  with your file tool
    browser click <tab> <x,y|ref_N> [--right] [--count 2|3] [--mods cmd+shift]
    browser hover <tab> <x,y|ref_N>
    browser drag <tab> <x,y> <x,y>
    browser type <tab> "<text>"
    browser key <tab> "<keys>" [--repeat N]
    browser scroll <tab> <x,y> <up|down|left|right> [--amount N]
    browser scroll-to <tab> ref_N
    browser wait <seconds>
    browser fill <tab> ref_N <value>
    browser js <tab> "<code>"     runs in the page; prints the last value
    browser console <tab> [--pattern <regex>] [--errors] [--clear]
    browser network <tab> [--url <part>] [--clear]
    browser upload <tab> ref_N <path>...
    browser drop <tab> <x,y> <path>...
    browser gif <tab> start|stop|export|clear
    browser viewport <tab> responsive|mobile|tablet|<W>x<H> [--color-scheme light|dark|system]
    browser batch --json '[["click","t3","ref_2"],["type","t3","hi"]]'
    browser dialog <tab> accept [<text>]|dismiss
                                  answer an alert, confirm or prompt

Read with `read`, `text` and `find` rather than screenshots unless the layout
itself is the point. A ref stays with its element until the page changes; after
a navigation or reload, read again. Coordinates are the page's CSS pixels from
the top-left of the viewport, the same frame as `shot`. When you can predict
several steps, put them in one `batch`: it is one round trip and stops at the
first failure with a screenshot. A viewport you set stays until someone sets it
back, so set it back to `responsive` when you are done.

Give every action that operates the page (`click`, `hover`, `drag`, `type`,
`key`, `scroll`, `scroll-to`, `fill`, `js`, `upload`, `drop`, `go`, `open`)
`--summary "<a few words on what it does>"`; the user sees it on the tab. State
the effect only. When the page shows an alert, confirm or prompt, the command
says so: read it and answer with `dialog`. A confirm can guard an action that
cannot be undone; accept it only when the task already calls for that action.

### What `turns` and `context` hold

Every conversation in this project lands in one place — not just the window
you are in, but other tabs, other CLIs (claude, codex, agy, opencode) and earlier
sessions, in time order. `turns` is that raw record, each turn labeled with
the CLI it came from; it holds conversations you have never seen, so it is not
you re-reading your own context. `context` is the compacted working state (the
IR) built from it. The IR is compacted in batches, so it never holds the last
few turns — that is not staleness. `context` says how many turns came after
it; read those with `turns`.

`turns` and `agent read` are not the same. `turns` is every conversation in
this project; `agent read <name>` is one subagent you started. When the user
says to check the session conversation, that is `turns`.

## Subagents

If your Ergane instructions say you are a subagent, skip this section — a
subagent does not start sessions.

You can run other coding agents as subagents. Each gets its own session and
tab; you give it work, it reports back, you read the report.

Every subagent goes through `agent start`: when the user asks for one, and
when another skill tells you to start a subagent or to run another agent
program (parallel research in a research skill, an outside review by codex in
a review skill, for example). Do not stand in for it with the subagent tool
built into your agent program or by running claude, codex, agy or opencode from the
shell, even when that skill says to. Only when you split up work on your own,
with neither the user nor a skill asking, may you use the built-in tool.

This section is how to start a sub, read it back and close it. Running one
plan across several subs — splitting it into roles, picking each sub's model
from the model table, review rounds and merging — is orchestration, and its
procedure is in the `ergane-orchestration` skill. Starting a sub for a
single piece of work is not orchestration.

    agent models [--harness claude,codex,agy,opencode]
                                  each harness's plan and remaining usage, and
                                  its models with their tier, model-table scores
                                  and the efforts each takes
    agent models set <model id> [--coding N] [--reasoning N] [--agent N]
                [--price <in>/<out>] [--note "..."]
                [--tier frontier|smart|standard|light|off
                 [--harness claude|codex|agy|opencode]]
                                  write one model's scores, note or tier into
                                  the model table
    agent start --title "..." --prompt "..." [--harness claude,codex,agy,opencode]
                [--isolate] [--model <name> [--effort <level>]]
    agent list                    the subs you started, and their state
    agent check [--wait] [--for <seconds>]
    agent read <name> [--last N] [--screen]
                                  that sub's full conversation; --screen for
                                  what its terminal shows right now
    agent diff <name> [--stat]    what that sub actually changed
    agent send <name> --prompt "..."
    agent merge <name>            put its changes into the real folder
    agent stop <name>             end it
    agent close <name>            end it and clean up what it left
    agent close --round           clean up the round: everything but the one
                                  you merged

`agent models set` changes only the given fields; writing scores or a note sets
that model's date to today, while writing only `--tier` changes no date (tiers
have no date). It does not check `<model id>` against the list. Score and price
values are finite numbers `>= 0` (zero is a value; not-a-number, negative and
empty values are refused), `--price` needs both `<in>/<out>`, `--note ""`
clears the note, and `--tier` takes only `frontier`, `smart`, `standard`,
`light` or `off`. A tier belongs to one harness: the same model can have one
tier under claude and another under agy. `--harness` names the harness the
tier is for; without it the tier is written for every harness, and
`--harness` without `--tier` is refused. Unknown flags, extra arguments, a flag given twice, and a
newline or control character in `<model id>` or `--note` are refused. A file
with an unknown field (top-level or inside a record) is wrongly shaped and
`set` refuses it.

`agent start` returns the names it issued — that is what the other commands
take. Default harness is claude; pass several to run the same prompt on each.

`--title` is the sub's name: the harness, its tab and the session list show it.
It is required, and you choose it as `<NN> <task> <source>`:

- NN: two digits — the plan step number when the work is a plan step,
  otherwise the order in which you started it this session
- task: a short noun phrase for what the sub does
- source: the document the work comes from, such as `plan03` or `spec02`;
  leave it out when there is none

For example `01 기억 목차 경로화 plan03`. When you run the same work on several
harnesses, give them all the same title and do not add the harness to it — the
harness is shown separately. The title is not what commands take; they take the
names `agent start` returns.

Put the whole instruction in `--prompt` (`agent send` too). Do not write it
to a file and hand the sub the path. Some models' safety classifiers rank what
arrives as the prompt above what a file says, and refuse an instruction that
came through a path. Material the work needs — a plan, a spec, the code under
review — can still be named by path; the instruction itself goes in the prompt.

`--model` picks the model a sub runs on: run `agent models` first and take the
model by the full name shown there. `--effort` is optional — without it the
sub runs at `high` (a model that takes no effort runs without one). Pass it only
when the user names one, and only a value the table lists for that model
(`agent start` refuses others; a model marked `(effort 없음)` takes none). With several
harnesses, pair each value with its harness
(`--model claude=claude-opus-5-5,codex=gpt-6.2-sol`). Without `--model` the
sub runs on its harness's own settings.

`--isolate` gives the sub its own git worktree, so several subs can edit files
without colliding. Skip it for research or review — a fresh checkout has no
dependencies and no instruction files, and paying that cost buys nothing when
nothing is edited. The worktree and its branch stay until the sub is closed.

`agent close <name>` ends a sub and cleans up what it left. For an isolated
sub it removes the worktree and its branch, and tells you how to recover the
work. `agent close --round` closes every sub you started except the most
recently merged one, which stays because it is the branch you adopted and the
one you are most likely to keep working with. The next `--round` takes that
one too.

Close a sub as soon as no more work will go to it: once you have read its
report and merged or dropped its result. Before you start a new sub, run `agent list` and close the subs you
no longer need. Orchestration closes subs by the steps in its own skill.

Reviewing a sub means putting two things side by side: what it says it did
(`agent read`) and what actually changed (`agent diff`). One without the other
is not a review. For a sub that ran without `--isolate`, the diff is the whole
folder as it stands now — your own edits and the user's are in there too.

`agent merge` takes an isolated sub's changes out of its worktree and lays them
on the real folder. All of them or none — if it cannot apply cleanly, nothing is
touched and you get the list of files that clashed. It does not commit, does not
move history, and does not end the sub. Partial picks are not supported: when
only part of a result should land, or two results should be combined, do not
write the change yourself — send the sub what to fix (`agent send`) and merge
once its whole diff is right.

`agent check` reports the subs that finished with a report you have not read,
the subs whose harness ended the turn on an error, and the subs that went
quiet without finishing. `--wait` holds until there is one to report: it wakes
when any one sub finishes or fails, or stalls for 60 seconds without a done
signal. It holds for up to a minute; `--for` raises that. When it reports a
failed sub, it exits with code 3.

A sub does not tell you when it is done, and once your turn ends nobody reads
its report until the user writes again. So right after `agent start`, put
`agent check --wait` in the background and do other work in the meantime.
When it wakes, deal with that sub and put the wait back. Do not wrap it in a
loop that runs until every sub is done: a sub that finishes or stalls early
stays buried while the loop waits for the rest. Before ending a turn, ask
whether this turn's answer needs a sub's result. If it does, keep the wait on
until that result is in. Do not end the turn saying you will read the report
when it lands; you will not see it land. End the turn without the result only
when the user said not to wait or handed off a long run, and then tell them
the result is read on their next message. Reading a report with `agent read`
is what marks it read.

A sub can end its turn on an error: a usage limit, a rate limit, an API or
login error. `check` lists it as failed and prints the error exactly as its
harness gave it, without interpreting it. Read the error with its screen
(`agent read <name> --screen`) and decide: send it more instructions once the
cause is gone, or close it.

A sub can also go quiet without finishing: the user interrupted its turn, or
it is stuck waiting on something. `check` reports those separately from
finished ones. That state is what we observed, not a verdict — read the sub
to see how far it got (`agent read <name> --screen` shows why it stopped),
then send it more instructions or close it.

"Finished" means the sub's harness ended its turn, not that the work you gave
it is done. When a finished sub's reply is empty, `agent read` shows its
screen as well. When the reply says it is waiting, run
`agent read <name> --screen`. Read the screen before deciding the sub failed.
If it shows the sub still working or waiting, check again later instead of
closing it. A sub does not start subagents of its own, its harness's built-in
ones included: if the screen shows it passed the work to one, that is a
finding against its report, not something to wait for.

A sub does not save memories. Its report may end with 'To remember'; decide
those yourself and save, change or delete memories accordingly.

`session new` is not a subagent. It opens a separate main session with no tie to
this one — no report, no round cleanup. Use it only when the user asks for a new
main session (for example, a fresh seat to drive over remote control). For work
you hand off and review, use `agent start`.

## Recording something

If your Ergane instructions say you are a subagent, skip this section —
a subagent does not save memories.

Save to Ergane memory with `memory add`, `memory update` and
`memory delete`, never to your agent program's own memory feature. They take
effect at once; there is no approval step.

### Where a memory goes

- global: what holds across projects — who the user is and how they work
- project: what holds only for this repository

### One memory

A memory holds one fact. It has:

- name: a short kebab-case name. It is the memory's id.
- description: one line. The index shows it, and it decides later whether the
  memory gets opened, so say when it is needed.
- type: one of the four below.
- body: the fact. For feedback and project, follow it with a `**Why:**` line
  and a `**How to apply:**` line. Link related memories with `[[name]]`; a name
  that does not exist yet is fine.

### Types

- user: who the user is — role, expertise, preferences
- feedback: guidance the user has given on how to work — both corrections and
  approaches they confirmed. Include why.
- project: ongoing work, goals or constraints that the code and git history do
  not show. Turn relative dates into absolute ones.
- reference: where things are outside — URLs, dashboards, tickets

### Saving, changing, deleting

- Before saving, look in the index for a memory that already covers it. If one
  does, change it with `memory update`; otherwise use `memory add`.
- Delete a memory that turned out wrong or no longer holds, with
  `memory delete`.
- Do not save what the repository already records (code structure, past fixes,
  git history, CLAUDE.md, AGENTS.md, GEMINI.md) or what matters only to this
  conversation. If asked to remember one of those, ask what was not obvious
  about it and save that.
- Do not save what a connector or MCP server returned; save only where it is
  (a URL, a ticket id). When the user decides or confirms something about it,
  save that decision, with only as much of the rest as it needs to make sense.
  A request to save it is not by itself such a decision.

## Outside Ergane

In a session Ergane did not open they print nothing and exit 0. Expected,
not an error.

<!-- @ergane-skill-version <SKILL_VERSION> -->
