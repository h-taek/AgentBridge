// 오케스트레이션 스킬 본문 (0.10.0 spec/04 §1·§2-3·§4·§5).
//
// 메인이 서브를 부리는 판단과 절차다: 모델표 채우기, 서브 고르기, 나누기, 지시문, 검수, 사람에게
// 올리기, 서브 평가 기록. 명령 사용법은 싣지 않는다 — `agentbridge-cli` 스킬에만 있고, 이 스킬은
// 첫 줄에서 그 스킬을 먼저 열라고 한다. 그래서 실행 줄도 없고 설치 경로를 받지 않는다. 명령은
// `agentbridge-cli`처럼 실행 줄 뒤의 부분만 적는다.
//
// 본문은 영어다(기존 스킬과 같은 규칙). `agent models` 출력은 한국어라, 본문이 가리키는 출력의
// 낱말(`표에 없음`, `(effort 없음)` 등)은 출력에 찍히는 그대로 적는다.
//
// 설치·갱신·제거는 다른 스킬과 같은 자리, 같은 시점이다(skillInstaller).

export const ORCHESTRATION_SKILL_DIR_NAME = 'agentbridge-orchestration';

export function renderOrchestrationSkillMarkdown(): string {
  return `---
name: agentbridge-orchestration
description: >-
  Use when the user asks to run one plan or body of work across several
  subagents — splitting it into roles, choosing each sub's model from the model
  table, reviewing what comes back in rounds and merging the results ("이 계획
  서브들로 나눠서 돌려", "오케스트레이션해", "orchestrate this plan"). Covers
  the model table, choosing a model for each sub, splitting work, writing the
  instruction, reviewing, and recording how a model did. Not for starting a
  single sub for one piece of work — that is in the agentbridge-cli skill. Not
  for a session that is itself a subagent.
---

# Orchestrating subagents

Open the \`agentbridge-cli\` skill before this one. Command usage lives there:
the run command and every command's arguments. Commands here are written as
the part after the run command, the way that skill writes them.

If your AgentBridge instructions say you are a subagent, do not use this
skill — a subagent does not start subagents.

This skill is the judgment and the procedure for running other agent sessions
as subagents. You are the main session — the one that started the subs — and
you sit in the orchestrator's seat: you judge and verify, and you do not build
the work yourself. A sub is a session started with \`agent start\`.

## Check the model table first

Do this before anything else, every time you open this skill.

Run \`agent models\`. Under each harness it lists the models, and beside each
model its tier (\`frontier\`, \`smart\`, \`standard\`, \`light\`, \`off\`, or \`등급 없음\`
when unset) and what the model table holds for it: 코딩 (coding), 추론
(reasoning), 에이전트 (agent), 가격 (price, input / output), and 확인, the date
the score record was last written. The model table is a file on this machine
that you fill in yourself; it ships empty. A model with no scores reads
\`표에 없음\` (not in the table), a single missing score reads \`없음\`, and notes
are gathered at the bottom under \`비고\`, each with its own date. Tiers do not
come from llm-stats — the user sets them — and a seven-day refresh leaves tiers
untouched.

- If the table was last refreshed seven days ago or more — the oldest date
  shown anywhere in \`agent models\`, beside the model rows and under \`비고\` at
  the bottom (a full refresh writes every model on the same day, so the oldest
  date is the last full refresh; a day on which only one new model was written
  does not count) — fetch the page once and write every model again; llm-stats
  keeps changing the indices of models it already lists.
- Otherwise, fill only the models marked \`표에 없음\` that have no note.
- A model too new to be on llm-stats yet: leave its scores blank and go on.
  Say in its note that you did not find it, and why.
- After filling scores, if any model reads \`등급 없음\`, ask the user its tier —
  one question per model — using your harness's question tool (a tool that
  shows choices), or in chat waiting for the reply when your harness has no
  such tool. The choices are \`frontier\`, \`smart\`, \`standard\` and \`light\`, and
  the question tells the user to type \`off\` in the tool's free-text ("Other")
  field (the question tool takes at most four choices). When asking in chat,
  show all five (\`frontier\`, \`smart\`, \`standard\`, \`light\`, \`off\`). Put in each
  question that model's coding, reasoning and agent index and its input and
  output price per million tokens. Write the user's answer with
  \`agent models set <id> --tier <tier>\`. Never guess a tier yourself.

### The source

There is one source: the llm-stats.com leaderboard,
https://llm-stats.com/leaderboards/llm-leaderboard. Coding, reasoning and
agent are its Coding, Reasoning and Agent index; price is USD per million
tokens. Do not use its Data API — that needs a key.

The indices have no bands and no split by effort. Each one combines figures
the vendor published with third-party measurements, weighted by how much
evidence there is, so read them as an order between models.

### Looking a model up

1. Fetch the raw page with
   \`curl -sL https://llm-stats.com/leaderboards/llm-leaderboard\`. Do not use
   a page-reading tool (WebFetch and the like) — it summarizes what the page
   shows and loses the numbers.
2. In the raw text, turn every \`\\"\` into \`"\`, then find
   \`{"model_id":"<model id>"\`. The raw page holds every model, including
   the ones its visible table does not show (456 on 2026-11-29).
3. That model's record ends just before the next \`{"model_id":"\`. Read
   values only inside that span — past it you are reading the next model's
   values.
4. \`index_code\` is coding, \`index_reasoning\` is reasoning, \`index_agents\`
   is agent, and \`input_price\` / \`output_price\` are the price. Do not write
   a value that is \`null\`.
5. If the id in the harness's list ends in an effort suffix (agy's \`-high\`,
   \`-low\` and so on), drop the suffix and search again. If there is still no
   record, look for the one that matches by name; if there is none, say so in
   the note.

### Writing it down

Write through \`agent models set\` — its flags and value rules are in the
\`agentbridge-cli\` skill. Never edit the file.

- For the model id, use the name exactly as \`agent models\` shows it, even
  where llm-stats spells its \`model_id\` differently.
- If the source does not have the model, write no scores — it stays
  \`표에 없음\` — and say so in the note.
- If the source lacks a price or has only one of input and output, do not
  write a price; say so in the note.
- A note is for what saves the next lookup, such as why a score or price is
  blank; once noted, do not look that model up again until the seven-day
  refresh.
- Write a tier only from the user's answer ('Check the model table first').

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
  evaluation memory (\`memory read sub-evaluation\`; it is in the global memory
  index). A case about a model \`agent models\` no longer lists is not
  evidence. When a recorded case decided the choice, tell the user in one
  line which one.
- Each role has a default tier from the model table's tier column (\`frontier\`,
  \`smart\`, \`standard\`, \`light\`, from highest to lowest; \`off\` means disabled).
  Within that tier, pick the model using the axes above and price.
  An \`off\` model is blocked by the user: never choose an \`off\` model in any
  case, and never offer it as a candidate in the role table or in a question to
  the user.

  | Role | Tier |
  | --- | --- |
  | Implementation touching one or two files with a clear spec, mechanical work | \`light\` |
  | Other implementation, multi-file integration, research, exhaustive checks, measurements | \`standard\` |
  | Implementation that takes design judgment | \`smart\` |
  | Review or re-review: mechanical diff | \`light\` |
  | Review or re-review: diff that takes judgment (neither mechanical nor large or risky) | \`standard\` |
  | Review or re-review: large or risky diff (money, permissions, migrations, concurrency, deletion, security) | \`smart\` |
  | Plan review before work starts, final whole review | \`frontier\` |

  A re-review takes its tier the same way, from the nature of that fix diff —
  not from the implementer's tier. Go one tier up only when the same work has
  failed once (a fix round left findings open, or the sub reported BLOCKED).
- Always ask the user before using \`frontier\` — even when the role table says
  \`frontier\` — whether to use \`frontier\` or \`smart\`, the same way as in 'Check
  the model table first' (your harness's question tool, or chat when it has
  none). Include in the question each candidate model from both tiers with its
  coding, reasoning and agent index and its input and output price per million
  tokens.
- Effort: do not pass \`--effort\`. Pass \`--model\` only; the sub runs at that
  harness and model's own default effort. Set how hard the work is through the
  tier, not the effort. Pass \`--effort\` only when the user names one.
- Do not infer the vendor from the harness name — agy runs Claude models. The
  model tells you the vendor.
- Work you will review yourself: you are the reviewer, so choose the
  implementer by the reviewer rule in 'Reviewers', read from your side.
  Prefer a model from a vendor other than yours; failing that, a model other
  than yours.
- Do not pile the work onto one harness.
- When the user names the harness, a non-\`off\` model or the effort, that is the
  choice.

### Remaining usage — check it before every hand-off

Right before each \`agent start\` and each \`agent send\`, run
\`agent models --harness <harness>\` for the harness you are about to use. No
hand-off goes out without that run in front of it.

- Decide and report from that run only. A number you read earlier in the
  conversation is out of date: every sub that ran since then used some of it,
  and one sub run can take a large share of a five-hour window.
- When you tell the user how much a harness has left, copy that run's line as
  printed. Never say a harness is at 100% or has plenty left without it.
- Do not choose a harness that does not have enough left to finish the work.
- When a sub stops on a usage limit (\`agent read <name> --screen\` shows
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
- Right after starting subs, put the wait in the background:
  \`agent check --wait\`. It wakes when any one sub finishes, or stalls for 60
  seconds without a done signal. When it wakes, deal with that sub and put
  the wait back. Do not wrap it in a loop that runs until every sub is done —
  a sub that finishes or stalls early stays buried while the loop waits for
  the rest. Do other work in the meantime.
- An isolated task that depends on an earlier one starts only after you have
  merged the earlier result and committed it. An isolated worktree branches
  from a commit, so changes that are merged but not committed are not in it.

## The instruction

The whole instruction goes in \`--prompt\`. Give it these fields:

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

- git: An \`--isolate\` sub commits its work. It does not push, merge, rebase,
  delete branches, or run any command that reaches a remote or the main
  folder. A sub without \`--isolate\` runs no git commands.
- Environment: A failure caused by the environment is reported, not worked
  around.
- Subagents: The sub starts no subagents of its own — neither AgentBridge
  subs nor its harness's built-in subagent tool.
- Questions and stopping: Before starting, the sub looks for the spots that
  will be a problem and asks them all at once. During the work, if a
  situation comes up where behavior could change and no rule decides it, it
  stops and reports. Every other choice it makes itself and lists in the
  report.
- Report: The first line is one of four states — DONE / DONE_WITH_CONCERNS /
  NEEDS_CONTEXT / BLOCKED — then the commit (if any), one line of test
  results, and concerns. Details go below that, in the same final reply; you
  read it with \`agent read\`. The report is the sub's last reply, not a file —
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

## Reviewers

- The implementer runs the tests and checks its own change before it reports.
  That self-check does not replace review. Review is done by a session other
  than the implementer.
- The reviewer rule: the reviewer's tier is the review tier in the 'Choosing a
  sub' role table — the nature of the diff. Among the harnesses you can use,
  choose in this order: a model from another vendor, then another model from
  the same vendor, then a new session of the same model.
- One review sub per stage. Do not skip mechanical work — review it on \`light\`.
  Work that takes judgment, a large diff, a risk area (money, permissions,
  migrations, concurrency, external input) and the plan review before work
  starts are reviewed at the tier in the 'Choosing a sub' role table. The
  review sub finds candidate findings; you check them and give the verdict. In
  the plan review you wrote the plan, so you count as the implementer when
  choosing the reviewer. Review the plan again only when the review changed it
  substantially.
- The unit of review is the parallel batch. When several implementation subs
  ran in parallel, put one review sub on the batch, not one per sub; when a
  single sub ran, put one on that sub. Review a batch once on the single merged
  diff, after merging and committing all of the batch.
- Only the final whole review can have multiple reviewers: one per harness the
  user uses (three if they use all three, one if they use one), at the tier in
  the 'Choosing a sub' role table. It has no single implementer to go by — each
  task had its own. When one of the user's harnesses cannot be used right now
  (a usage limit, for one), reduce the number of reviewers by that many — never
  fill its place from the remaining harnesses.
- The reviewers of the final whole review do not see each other's results.
  Do not have them debate.
- Combine the findings. Group only findings that are the same, and keep a
  finding that only one reviewer made. How many reviewers found something is
  not grounds for a verdict.
- Re-check the findings yourself, against the code, however many there are.
  Do not hand the re-check to a sub: whether a finding holds turns on the
  spec's decisions, the interfaces earlier tasks fixed and the verdicts
  already given, and that context is yours. The verdict is yours too.
- Do not tell a reviewer "do not raise this". Tell reviewers to treat the
  implementer's report as unverified claims.

## Review procedure

1. Before handing off: write down the base commit. Then run \`agent list\`
   and close every sub whose part is over by step 12.
2. When a report arrives: sort it by its state. A DONE_WITH_CONCERNS whose
   concern is about correctness or scope is settled before review.
   NEEDS_CONTEXT: add the context and hand the work off again. BLOCKED:
   choose one of more context, a higher model, splitting the task, or
   changing the plan. Never send the same model back with nothing changed.
   Guessing words in the report ("probably", "should") are written down as
   unverified claims.
3. Merging: merge the implementation sub's result with \`agent merge\` and
   commit it (for a parallel batch, merge all of the batch and commit). After
   merging, run the integration tests and List B once, then run the batch
   review ('Reviewers') on that merged diff. Do not close an implementation
   sub before that review's verdict: its fixes go back to it (step 10).
4. Scope: check that every changed file is on the owned-files list, that no
   file of the handed-off scope is missing and none appeared unasked, and
   that there is no trace of a forbidden git command. A change to a file off
   the list is a finding in itself.
5. Against the spec: pull the requirements out one line at a time — from the
   spec's clauses, the plan's interfaces and tests, and the reasons for
   decisions in PROGRESS. For each, point to the diff lines that implement it
   and mark it implemented, partial or missing. Then the other way: look for
   behavior no requirement asks for, and for places the sub misread. Where
   the spec is silent, the requirement is what a reasonable person would
   expect. An item the diff alone cannot settle is marked 'cannot verify',
   and you verify it yourself.
6. Tests: read the test output in the implementer's report as the evidence (do
   not rerun List A yourself — you run the full suite once after merging).
   Look for new skips and xfails. In the diff of the test files, check the
   reason for every line where an assertion changed: a fixed expectation
   turned into 'not empty', an exact comparison into a tolerance, a waiting
   assertion into an immediate one, and the like. Check that every new
   behavior has a test that catches it, and what stands in for each deleted
   test. Where the sub judged that something 'cannot be done' or 'brings no
   gain', reproduce the grounds.
7. Quality: look for the same pattern as the one fixed, elsewhere in the
   code. Ask for the line that grounds every claim of 'safe' or 'no effect'.
   Check that it is safe when run again, when it fails halfway, and when the
   file already exists. Check that names, error handling and the use of
   existing helpers match the code around them.
8. In a risk area, give the review sub the viewpoint of an attacker and of
   someone causing an outage.
9. Verdict: every finding gets its file:line grounds and a severity. A
   defect the plan itself asked for is still important. Set the severity
   again yourself, by the real effect on users.
   - critical — not moving on to the next batch or the final review until
     fixed.
   - important — this work cannot be trusted; fixed in this batch's fix
     rounds.
   - minor — you rule whether to fix it; a finding that is not needed is not
     fixed. A minor you rule to fix goes into this batch's fix bundle when the
     batch has a critical or important finding, and otherwise into the final
     review's fix bundle. Minor findings alone never open a fix round.
   A minor you rule not to fix goes in the ledger as 'awaiting permission',
   with the finding, its file:line grounds and why you are not fixing it; then
   carry on without stopping. A verdict that rejects a reviewer's critical or
   important finding as wrong is asked of the user on the spot.
10. Fixes: bundle the findings and send them to the original implementation
    sub with \`agent send\` — its context is still there. An isolated sub takes
    the merged result and fixes on top of it, then commits. Only when that sub
    is gone or stopped on a usage limit, start a new sub from the committed
    merge. Each round, re-review only that fix diff, at the tier its nature
    calls for. A fix report goes to re-review only when it has the tests, the
    commands and the output. At most three rounds; findings left after round 3
    go by 'Escalating to the user' — you rule on them, or ask.
11. Final whole review: hand the reviewers — one per harness the user uses
    ('Reviewers') — the ledger's deferred findings and verdicts along with the
    work. Once you have ruled on what they find, and before sending the fix
    bundle, ask the user about every finding marked 'awaiting permission', all
    at once. Bundle what the reviewers found, the minor findings you ruled to
    fix, and whatever the user told you to fix into one sub; re-review happens
    once.
    Heavy tests (the whole suite, model or machine tests) run once, after all
    fixes are in. A fix after that reruns only the tests that failed.
12. Closing: close each sub with \`agent close <name>\` the moment no more
    work will go to it. Do not wait for the rest of its batch or for the end
    of the round.
    - An implementation sub: right after the batch verdict when none of the
      fixes are its own; otherwise right after its own fix diff passes
      re-review. The final whole review's fixes go to a new sub (step 11), so
      they are no reason to keep it.
    - A sub whose work you drop or hand to another sub (a stalled one, for
      one): when you decide that.
    - A review sub: once you have read its report and ruled.
    - A sub whose result is not merged, such as a mockup or research: once you
      decide to use or drop its result.
13. Ledger: one file per plan at
    \`<AGENTBRIDGE_WS_DIR>/orchestration/<plan file name>.md\` (under
    \`~/agentbridge/workspaces/<workspace>/\`). The first line holds the plan
    file path and the base commit. Write each event as it happens: starting a
    sub (name, harness, model, effort, task), receiving a report (state,
    commit), merging (commit and full-suite test result), verdicts (what, why,
    and what it costs if wrong), fix rounds, deferred findings, and user
    decisions. After opening this skill or after your context was compacted,
    read that plan's ledger first, trust the ledger and \`git log\` over your
    own memory, and never hand off finished work again. The folder holds
    ledgers only — keep anything else (review transcripts and the like) out of
    it. Delete the
    ledger only once the final whole review and its fixes are done, no finding
    is left 'awaiting permission', and the orchestration is over, after
    reporting the list of verdicts to the user.

## Escalating to the user

- Stop and ask before anything irreversible, anything touching security, any
  side effect outside the workspace (merging a branch, pushing, publishing),
  any plan where every way forward is a guess, any verdict that changes the
  spec or behavior the user set, and any verdict that rejects a reviewer's
  important or critical finding.
- Report briefly at each stage — after the plan review, after merging each
  batch, after the final whole review: what was done, the verdicts you gave on
  the user's behalf, and what comes next. When there is nothing to ask, carry
  on without waiting.
- Of the choices a sub lists in its report, raise to the user the ones that
  fall under 'stop and ask' above.
- When a rule the user has not set becomes necessary, do not set it yourself —
  ask. What you decide stops at applying rules that are already set.
- When two models both want to change a direction the user set, do not
  decide — ask.
- When the work is done, report every verdict you gave on the user's behalf,
  leaving none out.

## Recording how a model did

After reviewing a sub, ask whether its result says something about the model
and effort it ran on — not about your prompt, the environment, or the harness
(a turn that ended early, a report that did not land). Record a case only
when one of these holds:

- you ran the same work on another model or effort and can compare them
- the same model and effort showed the same tendency a second time
- the user judged the sub's result in words about the model

One result on its own is not an evaluation. Judge from the diff and the test
results, not from the sub's report.

Every evaluation goes into one memory: \`--scope global --type feedback
--name sub-evaluation\`. Its body has one section per harness and model, and
each section is a one-paragraph conclusion followed by its cases. A case
carries the date, the effort, the kind of work (implement, review, research,
...), and what the diff and tests showed. The description is the conclusion so
far, in one line: which work each model and effort suit, and which they do not.

- The first time, \`memory add\`.
- After that, \`memory read sub-evaluation\`, then \`memory update\` it with the
  whole body — \`--body\` replaces everything, so pass what you read with the
  new case added.
- Keep the body within 20,000 characters: keep each model's recent cases and
  fold the older ones into that section's conclusion.
- Remove the section of a model \`agent models\` no longer lists — but only
  for a harness whose list that lookup actually returned. Leave the sections
  of a harness whose lookup failed, and of one left out with \`--harness\`.
`;
}
