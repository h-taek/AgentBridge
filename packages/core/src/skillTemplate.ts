// 전역 스킬 본문 (0.5.0 3단계 W4, B-5).
//
// 지시문만으로는 모델이 명령의 존재를 놓친다. 주입 텍스트 안의 한 문장이라 읽고 셸을 여는
// 단계가 하나 더 있고, B-4가 전부 모델의 자발적 호출에 걸려 있으므로 이 파일이 곧 제품 품질이다.
//
// 본문은 영어로 쓴다 — 모델 프롬프트 언어를 영어로 통일한다(훅 지시문과 같은 규칙). 사용자에게
// 내는 답은 사용자가 쓴 언어를 따르고, 그 규칙은 세션 시작 안내문이 싣는다(0.11.0 spec/01).
//
// 실행 경로는 설치 시점에 박힌다. `node`로 시작하는 형태를 쓰지 않는다 — 사용자 PATH에 node가
// 없으면 모델이 명령을 부르고 조용히 실패하고, 맥락이 전부 pull인 뒤라 그 세션은 맥락이 0이 된다.
//
// `uninstall`은 싣지 않는다. 사용자 명령이지 에이전트 명령이 아니다.

export const SKILL_VERSION = '0.8.0';
export const SKILL_DIR_NAME = 'agentbridge-cli';
// 0.10.0 이전의 스킬 폴더 이름. 설치와 uninstall이 우리 버전 표지가 있을 때만 걷는다(skillInstaller).
export const LEGACY_SKILL_DIR_NAME = 'agentbridge';

// 셸에서 그대로 쓸 수 있게 공백 있는 경로를 감싼다.
function quote(p: string): string {
  return /[\s'"$`\\]/.test(p) ? `'${p.replace(/'/g, `'\\''`)}'` : p;
}

// 모델이 실제로 치는 문자열의 앞부분. 스킬 본문과 claude의 허용 규칙(--allowedTools)이 같은
// 값을 써야 한다 — 둘이 어긋나면 모델이 부르는 족족 승인 창이 뜬다.
export function renderRunPrefix(opts: { execPath: string; cliPath: string }): string {
  return `${quote(opts.execPath)} ${quote(opts.cliPath)}`;
}

export function renderSkillMarkdown(opts: { execPath: string; cliPath: string }): string {
  const run = renderRunPrefix(opts);
  return `---
name: agentbridge-cli
description: >-
  Use when the user refers to earlier work or an earlier session ("아까 그거",
  "what we decided", "continue where we left off"), when looking for what was
  said in an earlier session ("이전 세션에서 뭐라고 했지", "what did we say
  last time"), when checking what was said in another session, tab or agent
  ("agy에서 뭐라고 했어", "코덱스 쪽 확인해"), when starting a task in a
  project not seen this session, when the answer turns on how this user works
  (style, tooling, workflow, conventions) or on this repository's own rules,
  when the user states something durable worth remembering, when the user asks
  to run work in another agent session ("서브에이전트 띄워", "run this in
  codex", "get a second opinion from another model", "run these in parallel")
  or asks about subagents already started ("서브 끝났어?", "보고 읽어줘"), or
  when a context or memory command fails and the wiring may be broken.
---

# AgentBridge

AgentBridge keeps working context across sessions and across coding agents.
None of it is in your prompt. If you do not run a command, you do not have it.

Every command is:

    ${run} <command>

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

- **Starting work on this project this session** — \`context\`
- **The user refers to something from before** ("아까 그거", "what we decided",
  "continue where we left off") — \`turns --last 5\`
- **Looking for what was said in an earlier session** ("이전 세션에서 뭐라고
  했지", "what did we say last time") — \`turns --last <N>\`, with N generous
- **Checking what was said in another session, tab or agent** ("agy에서 뭐라고
  했어", "코덱스 쪽 확인해") — \`turns --last <N>\`, with N generous
- **A question about a past decision's rationale, or how this user wants things
  done** (style, tooling, workflow, conventions) — find the entries in the
  memory index and \`memory read <id>\` them
- **A question about this repository's own rules or history** —
  \`memory project\`
- **Before recording anything** — read first, see below

The memory index is the normal lookup — its paths are in the session-start
notice. Pick entries by title and summary, then \`memory read\` them. For a
word that appears only inside bodies, search the memory folder that holds the
index with your own file search. Reading everything (\`--full\`) is for the
write path.

When a fact comes from long-term memory and you did not verify it this turn,
say so. It is a record from an earlier time — do not state it as though it is
still true today.

## Commands

Each line is the part after the run command.

    context                       compacted state of the current project
    turns --last 5                raw recent conversation
    memory read <id>              one entry in full, body included
    memory user                   the user's durable preferences (summaries)
    memory user --full            ... with full bodies
    memory project                what is durable about this repository
    memory add --scope project|user --category <c> \\
        --title "..." --summary "..." --body "..."
    memory update <id> [same flags]
    memory pending                proposals waiting for approval
    memory withdraw <proposal-id> take one back
    session new [--harness claude|codex|agy]
                                  open a new main session tab — only when the
                                  user asks for a new main session
    status                        whether the wiring is alive, when a command
                                  fails

Categories: role, repos, domain, workflows, conventions, infra, verification.

### What \`turns\` and \`context\` hold

Every conversation in this project lands in one place — not just the window
you are in, but other tabs, other CLIs (claude, codex, agy) and earlier
sessions, in time order. \`turns\` is that raw record, each turn labeled with
the CLI it came from; it holds conversations you have never seen, so it is not
you re-reading your own context. \`context\` is the compacted working state (the
IR) built from it. The IR is compacted in batches, so it never holds the last
few turns — that is not staleness. \`context\` says how many turns came after
it; read those with \`turns\`.

\`turns\` and \`agent read\` are not the same. \`turns\` is every conversation in
this project; \`agent read <name>\` is one subagent you started. When the user
says to check the session conversation, that is \`turns\`.

## Subagents

If the session-start notice says you are a subagent, skip this section — a
subagent does not start sessions.

You can run other coding agents as subagents. Each gets its own session and
tab; you give it work, it reports back, you read the report.

This section is how to start a sub, read it back and close it. Running one
plan across several subs — splitting it into roles, picking each sub's model
from the model table, review rounds and merging — is orchestration, and its
procedure is in the \`agentbridge-orchestration\` skill. Starting a sub for a
single piece of work is not orchestration.

    agent models [--harness claude,codex,agy]
                                  each harness's plan and remaining usage, and
                                  its models with their tier, model-table scores
                                  and the efforts each takes
    agent models set <model id> [--coding N] [--reasoning N] [--agent N]
                [--price <in>/<out>] [--note "..."]
                [--tier frontier|smart|standard|light|off]
                                  write one model's scores, note or tier into
                                  the model table
    agent start --prompt "..." [--harness claude,codex,agy] [--isolate]
                [--model <name> [--effort <level>]]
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

\`agent models set\` changes only the given fields; writing scores or a note sets
that model's date to today, while writing only \`--tier\` changes no date (tiers
have no date). It does not check \`<model id>\` against the list. Score and price
values are finite numbers \`>= 0\` (zero is a value; not-a-number, negative and
empty values are refused), \`--price\` needs both \`<in>/<out>\`, \`--note ""\`
clears the note, and \`--tier\` takes only \`frontier\`, \`smart\`, \`standard\`,
\`light\` or \`off\`. Unknown flags, extra arguments, a flag given twice, and a
newline or control character in \`<model id>\` or \`--note\` are refused. A file
with an unknown field (top-level or inside a record) is wrongly shaped and
\`set\` refuses it.

\`agent start\` returns the names it issued — that is what the other commands
take. Default harness is claude; pass several to run the same prompt on each.

Put the whole instruction in \`--prompt\` (\`agent send\` too). Do not write it
to a file and hand the sub the path. Some models' safety classifiers rank what
arrives as the prompt above what a file says, and refuse an instruction that
came through a path. Material the work needs — a plan, a spec, the code under
review — can still be named by path; the instruction itself goes in the prompt.

\`--model\` picks the model a sub runs on: run \`agent models\` first and take the
model by the full name shown there. \`--effort\` is optional — without it the
sub runs at that harness and model's default effort. Pass it only when the user
names one, and only a value the table lists for that model (\`agent start\`
refuses others; a model marked \`(effort 없음)\` takes none). With several
harnesses, pair each value with its harness
(\`--model claude=claude-opus-5-5,codex=gpt-6.2-sol\`). Without \`--model\` the
sub runs on its harness's own settings.

\`--isolate\` gives the sub its own git worktree, so several subs can edit files
without colliding. Skip it for research or review — a fresh checkout has no
dependencies and no instruction files, and paying that cost buys nothing when
nothing is edited. The worktree and its branch stay until the sub is closed.

\`agent close <name>\` ends a sub and cleans up what it left. For an isolated
sub it removes the worktree and its branch, and tells you how to recover the
work. \`agent close --round\` closes every sub you started except the most
recently merged one, which stays because it is the branch you adopted and the
one you are most likely to keep working with. The next \`--round\` takes that
one too.

Reviewing a sub means putting two things side by side: what it says it did
(\`agent read\`) and what actually changed (\`agent diff\`). One without the other
is not a review. For a sub that ran without \`--isolate\`, the diff is the whole
folder as it stands now — your own edits and the user's are in there too.

\`agent merge\` takes an isolated sub's changes out of its worktree and lays them
on the real folder. All of them or none — if it cannot apply cleanly, nothing is
touched and you get the list of files that clashed. It does not commit, does not
move history, and does not end the sub. Partial picks are not supported: when
only part of a result should land, or two results should be combined, do not
write the change yourself — send the sub what to fix (\`agent send\`) and merge
once its whole diff is right.

\`agent check\` reports the subs that finished with a report you have not read,
and the subs that went quiet without finishing. \`--wait\` holds until there is
one to report: it wakes when any one sub finishes, or stalls for 60 seconds
without a done signal. It holds for up to a minute; \`--for\` raises that.

A sub does not tell you when it is done, and once your turn ends nobody reads
its report until the user writes again. So right after \`agent start\`, put
\`agent check --wait\` in the background and do other work in the meantime.
When it wakes, deal with that sub and put the wait back. Do not wrap it in a
loop that runs until every sub is done: a sub that finishes or stalls early
stays buried while the loop waits for the rest. Before ending a turn, ask
whether this turn's answer needs a sub's result. If it does, keep the wait on
until that result is in. Do not end the turn saying you will read the report
when it lands; you will not see it land. End the turn without the result only
when the user said not to wait or handed off a long run, and then tell them
the result is read on their next message. Reading a report with \`agent read\`
is what marks it read.

A sub can also go quiet without finishing: the user interrupted its turn, it
hit a usage limit, or it is stuck waiting on something. \`check\` reports
those separately from finished ones. That state is
what we observed, not a verdict — read the sub to see how far it got
(\`agent read <name> --screen\` shows why it stopped), then send it more
instructions or close it.

"Finished" means the sub's harness ended its turn, not that the work you gave
it is done. When a finished sub's reply is empty, \`agent read\` shows its
screen as well. When the reply says it is waiting, run
\`agent read <name> --screen\`. Read the screen before deciding the sub failed.
If it shows the sub still working or waiting, check again later instead of
closing it. A sub does not start subagents of its own, its harness's built-in
ones included: if the screen shows it passed the work to one, that is a
finding against its report, not something to wait for.

Every read output item starts with its identifier (\`<category>/<slug>\`) —
that is what \`memory update\` takes.

\`session new\` is not a subagent. It opens a separate main session with no tie to
this one — no report, no round cleanup. Use it only when the user asks for a new
main session (for example, a fresh seat to drive over remote control). For work
you hand off and review, use \`agent start\`.

## Recording something

### The bar

Record only past this bar. Check in this order.

1. Did the user set this for the future? Record it if the user asked
   you to remember it, or set it as how things should go from now on.
   The test: would the user have said it even if you had done the work
   right? A rule they chose, yes. Pointing out a slip — "why didn't you
   read the existing code?" — no. It only came up because of the slip,
   so it is not this exception, however it is phrased, "from now on"
   included. A plain request to remember stays this exception even when
   it comes with a correction. Anything else goes to 2.

2. Would a capable model know or do this without being told? Then do
   not record it, and nothing below brings it back — not even a second
   time. This covers widely known facts about languages, libraries,
   tools and standards, and good practice a model follows unprompted.
   The test: if this entry were deleted, would a capable model work any
   differently? If not, it is not worth recording. What passes is what
   a model cannot work out on its own: a choice this user made where
   several reasonable options exist, knowledge newer than or outside a
   model's training, and this project's own settings. When a general
   practice comes with a choice of the user's attached, record only the
   choice.

3. Will it still be true, and still change how work is done, in a
   different task weeks from now? Do not record:
   - how to do the task in front of you — steps, workarounds, values
     that stop mattering when this task ends
   - a correction the user made to this turn's output, once it is fixed
   - a single incident. One correction is not a rule yet. Record it when
     it comes up a second time.

Most turns have nothing worth recording. Recording nothing is the default.

### Steps

When something clears the bar:

1. Pick the scope. \`--scope\` is required. It is \`--scope project\` unless the
   user said in so many words that this applies everywhere, across projects.
   A sentence that reads as general is still project scope until the user
   says so. Sub evaluations are the one exception — they are user scope; see
   the \`agentbridge-orchestration\` skill.
2. Read that side in full — \`memory user --full\` or \`memory project --full\`.
   Not a search: you need everything to know whether this is new. Read only the
   side you picked.
3. Nothing covers it — \`memory add\`. Something covers it —
   \`memory update <id>\`, passing only the flags you are changing.

Both go to a queue the user approves. They do not appear in reads until then.
\`memory update\` refuses an entry that already has a proposal pending. The
refusal carries that proposal's id and its body: merge your change into that
body, \`memory withdraw <proposal-id>\`, and send it again.

\`--summary\` is the conclusion — one or two sentences, what to do. \`--body\` is
the grounds: why it was decided, what it replaces, and the user's own wording
where the wording is the point. Do not paraphrase a phrasing preference.

### What counts as evidence

Weigh what you saw, in this order:

1. **What the user said.** Repetition, corrections (scope, order, wording), an
   interruption, a "do it again" — these are the signal. A correction of a slip
   against what a capable model already does is still not a rule — step 1 of
   the bar.
2. **Tool output.** What a command actually printed beats what anyone assumed.
3. **What you said.** Weakest. Your turns record what you tried, not what the
   user wants.

Throw away, first, anything that fails step 2 of the bar — what a capable model
would know or do without being told. Then: options that were discussed and not
adopted; proposals you made that the user did not take up; anything the
repository already states (its README, the code itself); anything an
instruction file that is always loaded already says (CLAUDE.md, AGENTS.md,
GEMINI.md); anything that only matters until this task ends; and a restatement of something already recorded, or a new case
of a lesson already recorded — that is \`memory update <id>\`, not a second
entry.

Record what would change how someone works next time.

### Taking a proposal back

When a proposal in the queue should not be there — wrong scope, below the
bar, a duplicate, or the user said not to keep it — run \`memory pending\`,
then \`memory withdraw <proposal-id>\`. To change a pending proposal, withdraw
it and add it again. Approved entries are not withdrawn; they change through
\`memory update <id>\`.

## Outside AgentBridge

In a session AgentBridge did not open they print nothing and exit 0. Expected,
not an error.

<!-- @agentbridge-skill-version ${SKILL_VERSION} -->
`;
}
