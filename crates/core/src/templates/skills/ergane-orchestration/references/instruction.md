# The instruction

The whole instruction goes in `--prompt`. Give it these fields:

- one line on where this task sits in the whole
- the goal
- the files it owns — everything else is read-only — and the files owned by
  the other subs running at the same time
- the paths of the requirement files
- the interfaces earlier tasks fixed
- your ruling on each ambiguous spot, settled in advance
- acceptance criteria
- the scope boundary

And state the rules the sub works under:

- git: An `--isolate` sub commits its work. It does not push, merge, rebase,
  delete branches, or run any command that reaches a remote or the main
  folder. A sub without `--isolate` runs no git commands.
- Environment: A failure caused by the environment is reported, not worked
  around.
- Subagents: The sub starts no subagents of its own — neither Ergane
  subs nor its harness's built-in subagent tool.
- Questions and stopping: Before starting, the sub looks for the spots that
  will be a problem and asks them all at once. During the work, if a
  situation comes up where behavior could change and no rule decides it, it
  stops and reports. Every other choice it makes itself and lists in the
  report.
- Report: The first line is one of four states — DONE / DONE_WITH_CONCERNS /
  NEEDS_CONTEXT / BLOCKED — then the commit (if any), one line of test
  results, and concerns. Details go below that, in the same final reply; you
  read it with `agent read`. The report is the sub's last reply, not a file —
  a file inside an isolated worktree ends up in the diff and the merge. A
  failure is told through the state.
- Material: Point to requirements, plans and the like by path. Material git
  does not track (gitignored docs, for one) is not in an isolated worktree,
  so give its absolute path in the main folder.

Tests are split before you hand off. Write two lists, each as commands, paths
and markers:

- List A — the sub runs it. The sub runs List A and every test it wrote or
  changed, in the foreground to the end, and pastes the output into its
  report.
- List B — you run it after merging. The sub does not run it; it says in its
  report which List B tests its change touches.
- What goes to List B is your call: tests that take a large share of the
  machine (a model, a GPU), tests that really run long, tests that touch
  shared state (a port, a database) and break each other when run in
  parallel, and tests that would be repeated if every parallel sub ran them
  (the whole suite, for one). Take running times from earlier runs or CI
  records; where there are none, time it once yourself.
- With a single sub, leave List B empty — that sub runs the full suite itself.
- When several subs edit code in parallel, each sub runs only its light List A
  (the fast tests its own change touches), and the full suite goes in List B so
  you run it once after merging all of them.
- A command on neither list that loads a model or runs the whole suite is
  treated as List B.
- After merging, run List B once, under the machine lock — model tests one at
  a time.

<!-- @ergane-skill-version <SKILL_VERSION> -->
