# Subagents

If your Ergane instructions say you are a subagent, do not use this
<!-- if coordinator -->
file — a subagent does not start sessions. An orchestrator is the exception:
it may start subs, but not another orchestrator.
<!-- if not coordinator -->
file — a subagent does not start sessions.
<!-- end -->

You can run other coding agents as subagents. Each gets its own session and
tab; you give it work, it reports back, you read the report.

This file is how to start a sub, read it back and close it. Running one
plan across several subs — splitting it into roles, picking each sub's model
from the model table, review rounds and merging — is orchestration, and its
procedure is in the `ergane-orchestration` skill. Starting a sub for a
single piece of work is not orchestration.

    agent models [--harness claude,codex,agy,opencode,hermes]
                                  each harness's plan and remaining usage, and
                                  its models with their tier, model-table scores
                                  and the efforts each takes
    agent models set <model id> [--coding N] [--reasoning N] [--agent N]
                [--price <in>/<out>] [--note "..."]
                [--tier frontier|smart|standard|light|off
                 [--harness claude|codex|agy|opencode|hermes]]
                                  write one model's scores, note or tier into
                                  the model table
    agent start --title "..." --prompt "..." [--harness claude,codex,agy,opencode,hermes]
<!-- if coordinator -->
                [--isolate] [--orchestrator] [--model <name> [--effort <level>]]
                [--args "..."]
<!-- if not coordinator -->
                [--isolate] [--model <name> [--effort <level>]] [--args "..."]
<!-- end -->
    agent list                    the subs you started, and their state
    agent check [--wait] [--for <seconds>]
    agent read <name> [--last N] [--screen]
                                  that sub's full conversation; --screen for
                                  what its terminal shows right now
    agent diff <name> [--stat]    what that sub actually changed
    agent send <name> --prompt "..."
                                  more instructions; reopens a stopped sub
    agent merge <name>            put its changes into your working folder
    agent stop <name>             end it, keeping its conversation and worktree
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

Exit code 4 means the command stopped waiting while Ergane kept working. The sub
is probably starting: do not run `agent start` again, look at `agent list` after
a moment. `agent close`, `agent merge` and `session new` end the same way.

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

`--args "..."` adds launch arguments of the harness to this one sub — a Hermes
profile (`--args "-p <profile>"`), an extra folder (`--args "--add-dir <path>"`).
The value is one string: quotes work as in a shell and nothing is expanded. The
arguments go after the user's launch-argument setting, replace the same option
there, and stay with the sub when it is reopened. A call that uses `--args`
takes one harness. What Ergane sets itself (model, effort, which conversation
opens) is refused. `session new` takes `--args` the same way. A claude sub given
`--add-dir` with a folder not yet trusted in Claude Code stops each time it
opens, before doing any work, until a person answers in its tab.

`--isolate` gives the sub its own git worktree, branched from the last commit of
your working folder, so several subs can edit files
without colliding. Skip it for research or review — a fresh checkout has no
dependencies and no instruction files, and paying that cost buys nothing when
nothing is edited. The worktree and its branch stay until they are deleted.

<!-- if coordinator -->
`--orchestrator` lets the sub start subs of its own, for work big enough to be
planned, split and reviewed. Only a main session can use it. Give it together
with `--isolate`: the orchestrator's subs then branch from its worktree and
merge into it, and you merge the whole result once. Its subs are not in your
`agent list`; stopping or closing the orchestrator does the same to them.

<!-- end -->
`agent stop <name>` ends a sub but keeps its conversation, worktree and branch.
`agent send` to a stopped sub reopens it where it left off, with your
instructions as its next prompt. If its worktree was deleted, it is created
again: from the sub's branch if that is still there, otherwise from your last
commit.

`agent close <name>` ends a sub and cleans up what it left. For an isolated
sub it removes the worktree and its branch, and tells you how to recover the
work. `agent close --round` closes every sub you started except the most
recently merged one, which stays because it is the branch you adopted and the
one you are most likely to keep working with. The next `--round` takes that
one too.

Close a sub as soon as no more work will go to it: once you have read its
report and merged or dropped its result. Before you start a new sub, run `agent list` and close the subs you
<!-- if coordinator -->
no longer need. Orchestration closes subs by the steps in its own skill, and a coordinator
stops its threads instead of closing them.
<!-- if not coordinator -->
no longer need. Orchestration closes subs by the steps in its own skill.
<!-- end -->

Reviewing a sub means putting two things side by side: what it says it did
(`agent read`) and what actually changed (`agent diff`). One without the other
is not a review. For a sub that ran without `--isolate`, the diff is the whole
folder as it stands now — your own edits and the user's are in there too.

`agent merge` takes an isolated sub's changes out of its worktree and lays them
<!-- if coordinator -->
on your working folder — the project folder, or your own worktree when you are
an isolated orchestrator. All of them or none — if it cannot apply cleanly, nothing is
<!-- if not coordinator -->
on your working folder. All of them or none — if it cannot apply cleanly, nothing is
<!-- end -->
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
<!-- if coordinator -->
closing it. `agent list` shows an orchestrator whose turn ended while its own
subs still run as `서브를 기다리는 중`, and `check` does not report it. Any other
sub does not start subagents of its own, its harness's built-in
<!-- if not coordinator -->
closing it. A sub does not start subagents of its own, its harness's built-in
<!-- end -->
ones included: if the screen shows it passed the work to one, that is a
finding against its report, not something to wait for.

A sub does not save memories. Its report may end with 'To remember'; decide
those yourself and save, change or delete memories accordingly.

`session new` is not a subagent. It opens a separate main session with no tie to
this one — no report, no round cleanup. Use it only when the user asks for a new
main session (for example, a fresh seat to drive over remote control). For work
you hand off and review, use `agent start`.

<!-- @ergane-skill-version <SKILL_VERSION> -->
