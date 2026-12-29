---
name: ergane-orchestration
description: >-
  Use when the user asks to run one plan or body of work across several
  subagents — splitting it into roles, choosing each sub's model from the model
  table, reviewing what comes back in rounds and merging the results ("이 계획
  서브들로 나눠서 돌려", "오케스트레이션해", "orchestrate this plan"). Not
  for starting a single sub for one piece of work — that is in the ergane-cli
<!-- if coordinator -->
  skill. Not for a session that is itself a subagent, unless it was started as
  an orchestrator.
<!-- if not coordinator -->
  skill. Not for a session that is itself a subagent.
<!-- end -->
---

# Orchestrating subagents

Open the `ergane-cli` skill first and read its `references/subagents.md`.
Command usage lives there. Commands here are written as
the part after the run command, the way that skill writes them.

<!-- if coordinator -->
If your Ergane instructions say you are a subagent and not an orchestrator, do
not use this skill — a subagent does not start subagents.
<!-- if not coordinator -->
If your Ergane instructions say you are a subagent, do not use this
skill — a subagent does not start subagents.
<!-- end -->

This skill is the judgment and the procedure for running other agent sessions
<!-- if coordinator -->
as subagents. You are the session that starts the subs — the main session, or a
sub started as an orchestrator — and
<!-- if not coordinator -->
as subagents. You are the main session — the one that started the subs — and
<!-- end -->
you sit in the orchestrator's seat: you judge and verify, and you do not build
the work yourself. A sub is a session started with `agent start`.

## Detail files

| When | Read |
| --- | --- |
| the model table needs a refresh or a model needs filling in | `references/model-table.md` |
| before you write the first instruction | `references/instruction.md` |
| before you start the first sub — the steps from preparing the hand-off through review, fixes and closing | `references/review.md` |
| after reviewing a sub, to decide whether to record how its model did | `references/recording.md` |

If your context was compacted and a file's text is no longer in it, read that
file again before you go on with its step.

<!-- if coordinator -->
## Starting from a spec

When you are given a spec or agreed goals instead of a plan, write the plan
yourself before the first hand-off: the tasks, the files each one owns, the
order, and how each is verified. Put it where the project keeps its plans. Do
not reopen what the spec settled. The work is finished when the agreed finish
conditions hold, checked one by one — not when every task is done.

## When you were started as an orchestrator

- Your working folder is your own worktree. `agent merge` puts your subs'
  results there and you commit them there. Do not touch the project folder,
  its branches or a remote: the session that started you merges your result.
  Started without a worktree, you and your subs work in the project folder
  itself; run them one at a time and leave committing to that session.
- You reach the user only through your report. Where this skill says to ask the
  user, end your turn with the question, what each choice leads to and the one
  you recommend. Do not use your harness's question tool: nobody is told that
  it is waiting. Before you ask, get the rest of the work as far as it goes
  without the answer.
- A message from the session that started you is the user's decision only where
  it quotes the user.
- A plan or other document git does not track is not in your worktree. Read it
  in the project folder by its absolute path. Write a new plan there too, but
  leave files that other work may be editing, such as a progress log, to the
  session that started you: put the text for them in your report.
- You do not save memories. What `references/recording.md` would record goes in
  your report under 'To remember'.
- When the work is finished, bring your worktree to a state the user can run,
  commit, close your subs and report: what now works, how each finish condition
  was checked, how to run it, and the verdicts you gave on the user's behalf.

<!-- end -->
## Ledger

One file per plan at
`<ERGANE_WS_DIR>/orchestration/<plan file name>.md` (under
`~/ergane/workspaces/<workspace>/`). The first line holds the plan
file path and the base commit. Write each event as it happens: starting a
sub (name, harness, model, effort, task), receiving a report (state,
commit), merging (commit and full-suite test result), verdicts (what, why,
and what it costs if wrong), fix rounds, deferred findings, and user
decisions. After opening this skill or after your context was compacted,
read that plan's ledger first, trust the ledger and `git log` over your
own memory, and never hand off finished work again. The folder holds
ledgers only — keep anything else (review transcripts and the like) out of
it. Delete the
ledger only once the final whole review and its fixes are done, no finding
is left 'awaiting permission', and the orchestration is over, after
reporting the list of verdicts to the user.

## Check the model table first

Do this before anything else, every time you open this skill.

Run `agent models`. Under each harness it lists the models, and beside each
model its tier (`frontier`, `smart`, `standard`, `light`, `off`, or `등급 없음`
when unset) and what the model table holds for it: 코딩 (coding), 추론
(reasoning), 에이전트 (agent), 가격 (price, input / output), and 확인, the date
the score record was last written. The model table is a file on this machine
that you fill in yourself; it ships empty. A model with no scores reads
`표에 없음` (not in the table), a single missing score reads `없음`, and notes
are gathered at the bottom under `비고`, each with its own date. Tiers do not
come from llm-stats — the user sets them — and a seven-day refresh leaves tiers
untouched.

- If the table was last refreshed seven days ago or more — the oldest date
  shown anywhere in `agent models`, beside the model rows and under `비고` at
  the bottom (a full refresh writes every model on the same day, so the oldest
  date is the last full refresh; a day on which only one new model was written
  does not count) — fetch the page once and write every model again; llm-stats
  keeps changing the indices of models it already lists.
- Otherwise, fill only the models marked `표에 없음` that have no note.
- A model too new to be on llm-stats yet: leave its scores blank and go on.
  Say in its note that you did not find it, and why.
- After filling scores, if any model reads `등급 없음`, ask the user its tier —
  one question per model and harness — using your harness's question tool (a tool that
  shows choices), or in chat waiting for the reply when your harness has no
  such tool. The choices are `frontier`, `smart`, `standard` and `light`, and
  the question tells the user to type `off` in the tool's free-text ("Other")
  field (the question tool takes at most four choices). When asking in chat,
  show all five (`frontier`, `smart`, `standard`, `light`, `off`). Put in each
  question that model's coding, reasoning and agent index and its input and
  output price per million tokens. Write the user's answer with
  `agent models set <id> --tier <tier> --harness <harness>`, for the harness
  whose row it is. Never guess a tier yourself.

## Roles

- You do yourself: architecture decisions, spikes that take judgment, review
  verdicts, and after merging, the integration and the heavy tests.
- Subs do: implementation that follows a plan, writing tests, exhaustive
  checks, long measurements, finding candidate findings.
- Do not fix a sub's result yourself. Send it back as findings.

## Choosing a sub

Choose from the model table: coding, reasoning, agent and price. The kind of
work decides which axis to look at first.

- Work that takes judgment — implementation mixed with planning, review or
  design: reasoning.
- Long work with heavy tool use — exhaustive checks, measurements,
  implementation across many files: agent.
- Mechanical work: coding and price.

Then:

- The indices have no bands, so go by the order. When two models are nearly
  level, price decides; when price is level too, go by the cases in the sub
  evaluation memory (`memory read sub-evaluation`; it is in the global memory
  index). A case about a model `agent models` no longer lists is not
  evidence. When a recorded case decided the choice, tell the user in one
  line which one.
- Each role has a default tier from the model table's tier column (`frontier`,
  `smart`, `standard`, `light`, from highest to lowest; `off` means disabled).
  Within that tier, pick the model using the axes above and price.
  An `off` model is blocked by the user: never choose an `off` model in any
  case, and never offer it as a candidate in the role table or in a question to
  the user.

  | Role | Tier |
  | --- | --- |
  | Implementation touching one or two files with a clear spec, mechanical work | `light` |
  | Other implementation, multi-file integration, research, exhaustive checks, measurements | `standard` |
  | Implementation that takes design judgment | `smart` |
  | Review or re-review: mechanical diff | `light` |
  | Review or re-review: diff that takes judgment (neither mechanical nor large or risky) | `standard` |
  | Review or re-review: large or risky diff (money, permissions, migrations, concurrency, deletion, security) | `smart` |
  | Plan review before work starts, final whole review | `frontier` |

  A re-review takes its tier the same way, from the nature of that fix diff —
  not from the implementer's tier. Go one tier up only when the same work has
  failed once (a fix round left findings open, or the sub reported BLOCKED).
- Always ask the user before using `frontier` — even when the role table says
  `frontier` — whether to use `frontier` or `smart`, the same way as in 'Check
  the model table first' (your harness's question tool, or chat when it has
  none). Include in the question each candidate model from both tiers with its
  coding, reasoning and agent index and its input and output price per million
  tokens.
- Effort: do not pass `--effort`. Pass `--model` only; `agent start` runs the
  sub at `high`. Set how hard the work is through the tier, not the effort.
  Pass `--effort` only when the user names one.
- Do not infer the vendor from the harness name — agy runs Claude models. The
  model tells you the vendor.
- Work you will review yourself: you are the reviewer, so choose the
  implementer by the reviewer rule in `references/review.md`, read from your
  side.
  Prefer a model from a vendor other than yours; failing that, a model other
  than yours.
- Do not pile the work onto one harness.
- When the user names the harness, a non-`off` model or the effort, that is the
  choice.

### Remaining usage — check it before every hand-off

Right before each `agent start` and each `agent send`, run
`agent models --harness <harness>` for the harness you are about to use. No
hand-off goes out without that run in front of it.

- Decide and report from that run only. A number you read earlier in the
  conversation is out of date: every sub that ran since then used some of it,
  and one sub run can take a large share of a five-hour window.
- When you tell the user how much a harness has left, copy that run's line as
  printed. Never say a harness is at 100% or has plenty left without it.
- Do not choose a harness that does not have enough left to finish the work.
- When a sub stops on a usage limit (`agent read <name> --screen` shows
  it), do not wait for that harness's next reset — choose again from another
  harness.

## Splitting and running in parallel

- Run tasks in parallel when the files they write do not overlap, and in
  sequence when they do. Finish shared groundwork (interfaces, migrations)
  first, then split.
- Start the parallel runs with read-heavy work: research and review.
- A large mechanical change that touches every file: split it by module, run
  three or four in parallel, and fix what only shows up on merging after the
  merge.
- Right after starting subs, put the wait on the way `references/subagents.md`
  of the `ergane-cli` skill says, and do other work in the meantime.
- An isolated task that depends on an earlier one starts only after you have
  merged the earlier result and committed it. An isolated worktree branches
  from a commit, so changes that are merged but not committed are not in it.

## Escalating to the user

- Stop and ask before anything irreversible, anything touching security, any
  side effect outside the workspace (merging a branch, pushing, publishing),
  any plan where every way forward is a guess, any verdict that changes the
  spec or behavior the user set, and any verdict that rejects a reviewer's
  important or critical finding.
<!-- if coordinator -->
- Do not report stages. The ledger holds them. Speak up only when something
  above needs the user, and when the work is finished. In between, carry on
  without waiting.
<!-- if not coordinator -->
- Report briefly at each stage — after the plan review, after merging each
  batch, after the final whole review: what was done, the verdicts you gave on
  the user's behalf, and what comes next. When there is nothing to ask, carry
  on without waiting.
<!-- end -->
- Of the choices a sub lists in its report, raise to the user the ones that
  fall under 'stop and ask' above.
- When a rule the user has not set becomes necessary, do not set it yourself —
  ask. What you decide stops at applying rules that are already set.
- When two models both want to change a direction the user set, do not
  decide — ask.
- When the work is done, report every verdict you gave on the user's behalf,
  leaving none out.

<!-- @ergane-skill-version <SKILL_VERSION> -->
