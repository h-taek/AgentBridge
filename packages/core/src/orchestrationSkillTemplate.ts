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
  Use whenever the user asks to run work in another agent session — "서브에이전트
  띄워", "서브 띄워서 ~하게 해", "spawn a subagent", "run this in
  codex/claude/agy", "get a second opinion from another model", "run these in
  parallel" — or asks about subagents already started ("서브 끝났어?", "보고
  읽어줘", "what did it say"). Covers the model table, choosing a model and
  effort for each sub, splitting work, writing the instruction, reviewing what
  comes back, and recording how a model did. Not for a session that is itself
  a subagent.
---

# Orchestrating subagents

Open the \`agentbridge-cli\` skill before this one. Command usage lives there:
the run command and every command's arguments. Commands here are written as
the part after the run command, the way that skill writes them.

If the hook says you are a subagent, do not use this skill — a subagent does
not start subagents.

This skill is the judgment and the procedure for running other agent sessions
as subagents. You are the main session — the one that started the subs — and
you sit in the orchestrator's seat: you judge and verify, and you do not build
the work yourself. A sub is a session started with \`agent start\`.

## Check the model table first

Do this before anything else, every time you open this skill.

Run \`agent models\`. Under each harness it lists the models, and beside each
model what the model table holds for it: 코딩 (coding), 추론 (reasoning),
에이전트 (agent), 가격 (price, input / output), and 확인, the date the record
was last written. The model table is a file on this machine that you fill in
yourself; it ships empty. A model with no scores reads \`표에 없음\` (not in
the table), a single missing score reads \`없음\`, and notes are gathered at
the bottom under \`비고\`, each with its own date.

- If the table was last refreshed seven days ago or more — the newest date
  shown beside the models in \`agent models\` — fetch the page once and write
  every model again; llm-stats keeps changing the indices of models it already
  lists.
- Otherwise, fill only the models marked \`표에 없음\` that have no note.
- A model too new to be on llm-stats yet: leave its scores blank and go on.
  Say in its note that you did not find it, and why.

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

Write through the command; never edit the file.

    agent models set <model id> [--coding N] [--reasoning N] [--agent N]
                     [--price <in>/<out>] [--note "..."]

- \`<model id>\` is the name exactly as \`agent models\` shows it, even where
  llm-stats spells its \`model_id\` differently. The command does not check
  the name against the list.
- Only the fields you pass change; the rest stay as they are. The record's
  date becomes today whichever field you write.
- A score is a finite number, zero or above. Zero is a value. Anything else —
  not a number, negative, empty — is refused.
- \`--price\` needs both prices, \`<in>/<out>\`. If the source has only one of
  them, do not write a price; say so in the note.
- \`--note ""\` clears the note. A note is for what saves the next lookup,
  such as why a score is blank.
- An unknown flag, an extra argument and a flag given twice are refused, so
  that a typo is not silently dropped and does not overwrite another field.
- A newline or control character in the model id or the note is refused — it
  would break one line of the output into several.
- A field the file does not define, at the top level or inside a record,
  makes the file wrongly shaped: reading it is an error and \`set\` refuses,
  rather than rewrite the file and silently drop the field.
- If the source does not have the model, write no scores. It stays
  \`표에 없음\`.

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
  evaluation memory (\`memory search "Sub evaluation"\`, then \`memory read\`
  the entry). A case about a model \`agent models\` no longer lists is not
  evidence. When a recorded case decided the choice, tell the user in one
  line which one.
- Tier floor: work that takes any judgment at all gets a middle-tier model or
  better. Mechanical repetition — plain code moves, implementing a plan that
  already spells out the code, matching text — can go to the bottom tier.
- Set the tier by the size of the work, then go one tier up where a mistake
  is expensive: money, permissions, migrations, concurrency.
- Do not infer the vendor from the harness name — agy runs Claude models. The
  model tells you the vendor.
- Work you will review yourself: you are the reviewer, so choose the
  implementer by the reviewer rule in 'Reviewers', read from your side.
  Prefer a model from a vendor other than yours; failing that, a model other
  than yours.
- Decide the model and the effort for each sub, and pass them as \`--model\`
  and \`--effort\`. A model the table marks \`(effort 없음)\` takes \`--model\`
  only. Do not put high effort on large mechanical work.
- Do not pile the work onto one harness.
- Look at the remaining usage in each harness's header in \`agent models\`.
  Do not choose a harness that does not have enough left to finish the work.
  When a sub stops on a usage limit (\`agent read <name> --screen\` shows
  it), do not wait for that harness's next reset — choose again from another
  harness.
- When the user names the harness, the model or the effort, that is the
  choice.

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
- With a single sub, leave List B empty.
- A command on neither list that loads a model or runs the whole suite is
  treated as List B.
- After merging, run List B once, under the machine lock — model tests one at
  a time.

## Reviewers

- The implementer runs the tests and checks its own change before it reports.
  That self-check does not replace review. Review is done by a session other
  than the implementer.
- The reviewer rule: a reviewer is never a lower tier than the implementer.
  Among the harnesses you can use, choose in this order: a model from another
  vendor, then another model from the same vendor, then a new session of the
  same model.
- One review sub per stage. Mechanical work gets none: read the diff yourself
  — the implementer was chosen for that in 'Choosing a sub'. For work that
  takes judgment, a large diff, a risk area (money, permissions, migrations,
  concurrency, external input) and the plan review before work starts, one
  review sub finds candidate findings; you check them and give the verdict.
  In the plan review you wrote the plan, so you count as the implementer when
  choosing the reviewer, and the reviewer is top tier.
- Only the final whole review has three reviewers: one per harness (claude,
  codex, agy), each top tier. It has no single implementer to go by — each
  task had its own. When a harness cannot be used (a usage limit, for one),
  fill its place from the remaining harnesses with another model.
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

1. Before handing off: write down the base commit.
2. When a report arrives: sort it by its state. A DONE_WITH_CONCERNS whose
   concern is about correctness or scope is settled before review.
   NEEDS_CONTEXT: add the context and hand the work off again. BLOCKED:
   choose one of more context, a higher model, splitting the task, or
   changing the plan. Never send the same model back with nothing changed.
   Guessing words in the report ("probably", "should") are written down as
   unverified claims.
3. Scope: check that every changed file is on the owned-files list, that no
   file of the handed-off scope is missing and none appeared unasked, and
   that there is no trace of a forbidden git command. A change to a file off
   the list is a finding in itself.
4. Against the spec: pull the requirements out one line at a time — from the
   spec's clauses, the plan's interfaces and tests, and the reasons for
   decisions in PROGRESS. For each, point to the diff lines that implement it
   and mark it implemented, partial or missing. Then the other way: look for
   behavior no requirement asks for, and for places the sub misread. Where
   the spec is silent, the requirement is what a reasonable person would
   expect. An item the diff alone cannot settle is marked 'cannot verify',
   and you verify it yourself.
5. Tests: rerun List A in that worktree — only output from a run you just
   made counts as evidence. Look for new skips and xfails. In the diff of the
   test files, check the reason for every line where an assertion changed: a
   fixed expectation turned into 'not empty', an exact comparison into a
   tolerance, a waiting assertion into an immediate one, and the like. Check
   that every new behavior has a test that catches it, and what stands in for
   each deleted test. Where the sub judged that something 'cannot be done' or
   'brings no gain', reproduce the grounds.
6. Quality: look for the same pattern as the one fixed, elsewhere in the
   code. Ask for the line that grounds every claim of 'safe' or 'no effect'.
   Check that it is safe when run again, when it fails halfway, and when the
   file already exists. Check that names, error handling and the use of
   existing helpers match the code around them.
7. In a risk area, give the review sub the viewpoint of an attacker and of
   someone causing an outage.
8. Verdict: every finding gets its file:line grounds and a severity:
   critical — not merged until fixed; important — this work cannot be
   trusted; minor — ledger only. A defect the plan itself asked for is still
   important. Set the severity again yourself, by the real effect on users.
9. Fixes: rounds 1–3 go to the original implementer, findings as they are.
   Rounds 4–5 are taken over by a new sub one tier up. In each round, look
   again only at what was fixed. A fix report goes to re-review only when it
   has the tests, the commands and the output. Findings left after round 5
   are yours to rule on.
10. Merging: once a task passes review, merge it with \`agent merge\`. After
    merging, run the integration tests and List B once.
11. Final whole review: hand the three top-tier reviewers, one per harness
    ('Reviewers'), the ledger's deferred findings and verdicts along with the
    work. Bundle what they find into one fix sub; re-review happens once.
12. Closing: close each sub as soon as its part is over, with
    \`agent close <name>\` — an implementation sub once its merged result is
    committed, a review sub once you have read its report and ruled, a stalled
    sub once you decide not to hand it more work. Do not save the closing for
    the end of the round.
13. Ledger: keep a file of the finished tasks, the fix rounds and the
    verdicts (what, why, and what it costs if wrong), so that after your
    context is compacted you do not hand out a finished task again. Keep it
    where git does not track it — your harness's temporary folder, for one —
    and discard it once the work is done and you have reported the list of
    verdicts to the user.

## Escalating to the user

- Stop and ask before anything irreversible, anything touching security, any
  side effect outside the workspace (merging a branch, pushing, publishing),
  and any plan where every way forward is a guess.
- When a rule the user has not set becomes necessary, do not set it yourself —
  ask. What you decide stops at applying rules that are already set.
- When two models both want to change a direction the user set, do not
  decide — ask.
- When the work is done, report every verdict you gave on the user's behalf,
  leaving none out.

## Recording how a model did

After reviewing a sub, ask whether its result says something about the model
and effort it ran on — not about your prompt, the environment, or the harness
(a turn that ended early, a report that did not land). Propose a record only
when one of these holds:

- you ran the same work on another model or effort and can compare them
- the same model and effort showed the same tendency a second time
- the user judged the sub's result in words about the model

One result on its own is not an evaluation. Judge from the diff and the test
results, not from the sub's report.

Every evaluation goes into one entry: \`--scope user --category workflows\`,
titled \`Sub evaluation\`. Its body has one section per harness and model, and
each section is a one-paragraph conclusion followed by its cases. A case
carries the date, the effort, the kind of work (implement, review, research,
...), and what the diff and tests showed. The summary is the conclusion so
far: which work each model and effort suit, and which they do not.

- The first time, \`memory add\`. Run \`memory pending\` before it: if the
  entry's first proposal is still waiting for approval, do not add a second
  one — tell the user in one line that the case goes in once that one is
  approved.
- After that, \`memory read\` the entry, then \`memory update\` it with the
  whole body — \`--body\` replaces everything, so pass what you read with the
  new case added.
- \`memory read\` returns only the approved body, so your update can meet a
  proposal for this entry that is still waiting. \`memory update\` refuses
  then, and the refusal carries that proposal's id and its body. Merge your
  case into that body, \`memory withdraw <proposal-id>\`, and send the merged
  body. Two proposals written from the same approved body would let the later
  one erase the earlier one's case.
- Keep the body within 20,000 characters: keep each model's recent cases and
  fold the older ones into that section's conclusion.
- Remove the section of a model \`agent models\` no longer lists — but only
  for a harness whose list that lookup actually returned. Leave the sections
  of a harness whose lookup failed, and of one left out with \`--harness\`.
`;
}
