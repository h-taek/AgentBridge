// 스킬 본문의 문구 (0.9.0 spec/02 `session new`, spec/03 §3 / 0.10.0 spec/04 스킬 셋).
import { strict as assert } from 'assert';
import {
  renderSkillMarkdown,
  renderCleanupSkillMarkdown,
  renderOrchestrationSkillMarkdown,
  SKILL_VERSION,
} from '@agentbridge/core';

const OPTS = { execPath: '/usr/bin/node', cliPath: '/root/bin/agentbridge.js' };

// 본문은 줄바꿈 자리가 정해져 있지 않다 — 문장 단언은 공백을 한 칸으로 편 본문에 한다.
function flat(s: string): string {
  return s.replace(/\s+/g, ' ');
}

function frontmatter(md: string): string {
  return md.slice(0, md.indexOf('\n---\n', 4));
}

// frontmatter 뒤 본문의 문단들. 제목 줄은 문단으로 치지 않는다.
function bodyParagraphs(md: string): string[] {
  return md
    .slice(md.indexOf('\n---\n', 4) + 5)
    .split(/\n{2,}/)
    .map((p) => p.trim())
    .filter((p) => p.length > 0 && !p.startsWith('#'));
}

// `## 제목`부터 다음 `## ` 앞까지.
function section(md: string, heading: string): string {
  const start = md.indexOf(`\n${heading}\n`);
  assert.ok(start >= 0, `절이 없다: ${heading}`);
  const next = md.indexOf('\n## ', start + 1);
  return md.slice(start, next < 0 ? undefined : next);
}

describe('skill template — session new와 서브의 서브 금지 (0.9.0)', () => {
  const md = renderSkillMarkdown(OPTS);

  it('Commands 목록에 session new가 있다', () => {
    assert.ok(md.includes('session new [--harness claude|codex|agy]'));
  });

  it('Subagents 절이 서브는 건너뛰라고 한다', () => {
    // 제목 바로 다음 문단이다.
    assert.ok(
      flat(md).includes('## Subagents If your AgentBridge instructions say you are a subagent, skip this section — a subagent does not start sessions.'),
    );
  });

  it('Subagents 절 끝에 session new 단락이 있다', () => {
    const at = md.indexOf('`session new` is not a subagent.');
    assert.ok(at > 0);
    // 그 절 안이다 — 다음 절 제목보다 앞이다.
    assert.ok(at < md.indexOf('## Recording something'));
    assert.ok(at > md.indexOf('## Subagents'));
  });

  it('본문에 버전 표지가 있다 — 설치본 status가 읽는다', () => {
    assert.ok(md.includes(`<!-- @agentbridge-skill-version ${SKILL_VERSION} -->`));
  });
});

// 0.9.0 spec/06 — 서브 지시문은 파일 경로가 아니라 프롬프트로 넘긴다.
describe('skill template — 서브 지시문 전달 (0.9.0)', () => {
  const md = renderSkillMarkdown(OPTS);

  it('Subagents 절이 지시문을 --prompt에 다 넣으라고 한다', () => {
    const at = md.indexOf('Put the whole instruction in `--prompt`');
    assert.ok(at > md.indexOf('## Subagents'));
    assert.ok(at < md.indexOf('## Recording something'));
    assert.ok(flat(md).includes('Do not write it to a file and hand the sub the path.'));
  });
});

// 0.10.0 spec/04 §1·§1-1 — `agentbridge` 스킬은 CLI 사용법만 가진 `agentbridge-cli`가 된다.
describe('agentbridge-cli 스킬 (0.10.0 spec/04 §1)', () => {
  const md = renderSkillMarkdown(OPTS);
  const text = flat(md);

  it('cli — 이름과 발동 문구', () => {
    assert.ok(md.startsWith('---\nname: agentbridge-cli\n'), md.slice(0, 60));
    const front = flat(frontmatter(md));
    // 서브 하나를 띄우는 요청은 cli 몫이다 (0.11.0 spec/01 §6.1). 오케스트레이션은 계획을 나눌 때다.
    assert.ok(front.includes('서브에이전트 띄워'));
    assert.ok(front.includes('run this in codex'));
    assert.ok(front.includes('get a second opinion from another model'));
    assert.ok(front.includes('서브 끝났어?'));
    // 이전 세션에서 한 말 찾기, 다른 세션·탭·에이전트에서 한 말 확인.
    assert.ok(front.includes('이전 세션에서 뭐라고 했지'));
    assert.ok(front.includes('what did we say last time'));
    assert.ok(front.includes('agy에서 뭐라고 했어'));
    assert.ok(front.includes('코덱스 쪽 확인해'));
    // 저장하려 할 때와 다른 스킬이 서브를 시킬 때도 연다 (0.11.0 spec/02 §5.1).
    assert.ok(front.includes('when you are about to save, change or delete a memory'));
    assert.ok(front.includes('when another skill tells you to start a subagent or to run claude, codex or agy'));
  });

  it('cli — 다른 스킬이 시킨 서브도 agent start로 띄우고 직접 실행하지 않는다', () => {
    const sub = flat(section(md, '## Subagents'));
    assert.ok(sub.includes('when another skill tells you to start a subagent or to run another agent program'), sub);
    assert.ok(sub.includes('by running claude, codex or agy from the shell, even when that skill says to'), sub);
    assert.ok(sub.includes('Only when you split up work on your own, with neither the user nor a skill asking, may you use the built-in tool.'), sub);
  });

  it('cli — 보고를 읽고 정하면 닫고, 새 서브를 띄우기 전에 남은 서브를 닫는다', () => {
    const sub = flat(section(md, '## Subagents'));
    assert.ok(sub.includes('Close a sub once you have read its report and decided to merge or drop its result.'), sub);
    assert.ok(sub.includes('Before you start a new sub, run `agent list` and close the subs you no longer need.'), sub);
  });

  it("cli — 'When to run what'에 turns의 두 경우가 있다", () => {
    const when = flat(section(md, '## When to run what'));
    assert.ok(
      when.includes(
        '**Looking for what was said in an earlier session** ("이전 세션에서 뭐라고 했지", "what did we say last time") — `turns --last <N>`, with N generous',
      ),
    );
    assert.ok(
      when.includes(
        '**Checking what was said in another session, tab or agent** ("agy에서 뭐라고 했어", "코덱스 쪽 확인해") — `turns --last <N>`, with N generous',
      ),
    );
  });

  it('cli — 명령 사용법은 남고 운용 판단은 넘긴다', () => {
    const subs = section(md, '## Subagents');
    for (const kept of [
      'agent start --title "..." --prompt',
      'agent models set <model id>',
      'agent close --round',
      'agent check [--wait] [--for <seconds>]',
      '`agentbridge-orchestration`',
      '--model claude=claude-opus-5-5,codex=gpt-6.2-sol',
    ]) {
      assert.ok(subs.includes(kept), `있어야 한다: ${kept}`);
    }
    for (const gone of [
      'Evaluating the model a sub ran on',
      '(see below)',
      'write the combination yourself',
      'first do whatever does not depend on it',
      'hand the work to its own subagent',
      'claude=opus',
      // 모델을 고르는 판단은 오케스트레이션 스킬 몫이다(spec §5-2).
      'Use them when the user names one',
      'memory search "Sub evaluation"',
      // 서브마다 거는 대기와 화면 끝은 없다(spec §8은 없어졌다).
      'agent check [<name>]',
      'agent check <name>',
      'one wait per sub',
      'lines of its screen come with it',
      // 언제 닫는지는 오케스트레이션 스킬 몫이다(spec §5-6 12단계).
      'When a round is over',
      'when the round is over',
      'must be closed',
      'stop accumulating',
    ]) {
      assert.ok(!text.includes(gone), `없어야 한다: ${gone}`);
    }
  });

  // 0.10.0 spec/04 §5-2 — effort는 넘기지 않고 하니스·모델 기본값에 맡긴다.
  it('cli — --effort는 선택이고 넘기지 않으면 기본 effort로 돈다', () => {
    const subs = flat(section(md, '## Subagents'));
    assert.ok(subs.includes('`--model` picks the model a sub runs on'));
    assert.ok(subs.includes("`--effort` is optional — without it the sub runs at that harness and model's default effort."));
    assert.ok(subs.includes('Pass it only when the user names one'));
    assert.ok(subs.includes('[--model <name> [--effort <level>]]'));
  });

  it('cli — spec §5와 어긋나던 세 문장을 고쳤다', () => {
    const subs = flat(section(md, '## Subagents'));
    // merge: 메인은 서브 결과를 직접 고치지 않는다.
    assert.ok(subs.includes('do not write the change yourself — send the sub what to fix'));
    // check: 띄운 직후 백그라운드 대기를 걸고, 깨면 그 서브를 처리하고 다시 건다(spec §5-3).
    assert.ok(
      subs.includes(
        'So right after `agent start`, put `agent check --wait` in the background and do other work in the meantime.',
      ),
    );
    assert.ok(subs.includes('When it wakes, deal with that sub and put the wait back.'));
    assert.ok(subs.includes('Do not wrap it in a loop that runs until every sub is done'));
    assert.ok(
      subs.includes('it wakes when any one sub finishes, or stalls for 60 seconds without a done signal'),
    );
    // finished: 서브는 자기 서브를 띄우지 않는다.
    assert.ok(subs.includes('A sub does not start subagents of its own'));
    assert.ok(subs.includes('that is a finding against its report, not something to wait for'));
    // quiet: 멈춘 이유는 화면에서 읽는다.
    assert.ok(subs.includes('(`agent read <name> --screen` shows why it stopped)'));
  });

  // spec §1 — agentbridge-cli는 명령이 하는 일만 적는다. 언제 닫는지는 적지 않는다.
  it('cli — close는 하는 일만 적는다', () => {
    const subs = flat(section(md, '## Subagents'));
    assert.ok(
      subs.includes(
        '`agent close <name>` ends a sub and cleans up what it left. For an isolated sub it removes the worktree and its branch, and tells you how to recover the work.',
      ),
    );
    assert.ok(
      subs.includes('`agent close --round` closes every sub you started except the most recently merged one'),
    );
    // 오케스트레이션 스킬은 계획 하나를 여러 서브로 돌릴 때다 (0.11.0 spec/01 §6.1).
    assert.ok(subs.includes('is orchestration, and its procedure is in the `agentbridge-orchestration` skill.'));
    assert.ok(subs.includes('Starting a sub for a single piece of work is not orchestration.'));
  });

  // spec §1·§2-3 — 명령 사용법은 agentbridge-cli에만 둔다.
  it('cli — agent models set의 값·인자·파일 모양 규칙을 싣는다', () => {
    const subs = flat(section(md, '## Subagents'));
    const setRuleAt = subs.indexOf('`agent models set` changes only the given fields');
    assert.ok(setRuleAt > subs.indexOf('agent models set <model id>'));
    assert.ok(setRuleAt < subs.indexOf('`agent start` returns the names it issued'));
    for (const rule of [
      '[--tier frontier|smart|standard|light|off]',
      "`agent models set` changes only the given fields; writing scores or a note sets that model's date to today, while writing only `--tier` changes no date",
      'does not check `<model id>` against the list',
      'Score and price values are finite numbers `>= 0` (zero is a value; not-a-number, negative and empty values are refused)',
      '`--price` needs both `<in>/<out>`',
      '`--note ""` clears the note',
      '`--tier` takes only `frontier`, `smart`, `standard`, `light` or `off`',
      'Unknown flags, extra arguments, a flag given twice, and a newline or control character in `<model id>` or `--note` are refused.',
      'A file with an unknown field (top-level or inside a record) is wrongly shaped and `set` refuses it.',
    ]) {
      assert.ok(subs.includes(rule), `있어야 한다: ${rule}`);
    }
  });

  // 0.11.0 spec/02 §5.1 — 무엇을 어떻게 적는지는 이 스킬 한 곳에 둔다. 승인 단계는 없다.
  it('cli — 기록 절이 기록 지침을 싣고, 서브는 건너뛰며, 승인 단계가 없다', () => {
    const rec = flat(text.slice(text.indexOf('## Recording something'), text.indexOf('## Outside AgentBridge')));
    assert.ok(rec.includes('skip this section — a subagent does not save memories'), rec);
    assert.ok(rec.includes("never to your agent program's own memory feature"), rec);
    assert.ok(rec.includes('there is no approval step'), rec);
    for (const h of ['### Where a memory goes', '### One memory', '### Types', '### Saving, changing, deleting']) {
      assert.ok(rec.includes(h), h);
    }
    assert.ok(rec.includes('For feedback and project, follow it with a `**Why:**` line and a `**How to apply:**` line.'), rec);
  });
});

// 0.10.0 spec/04 §1·§2-3·§4·§5 — 서브를 부리는 판단과 절차.
describe('agentbridge-orchestration 스킬 (0.10.0 spec/04)', () => {
  const md = renderOrchestrationSkillMarkdown();
  const text = flat(md);
  const paragraphs = bodyParagraphs(md);

  function has(part: string, ...sentences: string[]): void {
    const body = flat(part);
    for (const s of sentences) assert.ok(body.includes(s), `있어야 한다: ${s}`);
  }

  it('orchestration — 이름과 발동 문구', () => {
    assert.ok(md.startsWith('---\nname: agentbridge-orchestration\n'), md.slice(0, 60));
    const front = flat(frontmatter(md));
    // 계획 하나를 여러 서브로 돌릴 때만 발동한다 (0.11.0 spec/01 §6.2).
    for (const s of [
      'run one plan or body of work across several subagents',
      '이 계획 서브들로 나눠서 돌려',
      '오케스트레이션해',
      'orchestrate this plan',
      'Not for starting a single sub for one piece of work — that is in the agentbridge-cli skill.',
    ]) {
      assert.ok(front.includes(s), `설명에 있어야 한다: ${s}`);
    }
    for (const s of ['서브에이전트 띄워', 'spawn a subagent', 'get a second opinion', '서브 끝났어?']) {
      assert.ok(!front.includes(s), `설명에 없어야 한다: ${s}`);
    }
  });

  it('orchestration — 첫 줄이 cli를 먼저 열라고 한다', () => {
    assert.ok(
      flat(paragraphs[0]).startsWith('Open the `agentbridge-cli` skill before this one.'),
      paragraphs[0],
    );
    assert.ok(flat(paragraphs[0]).includes('Command usage lives there'));
  });

  it('orchestration — 둘째 줄', () => {
    assert.equal(
      flat(paragraphs[1]),
      'If your AgentBridge instructions say you are a subagent, do not use this skill — a subagent does not start subagents.',
    );
  });

  it('orchestration — 실행 줄과 버전 표지를 싣지 않는다', () => {
    assert.ok(!md.includes('agentbridge.js'));
    assert.ok(!md.includes('@agentbridge-skill-version'));
  });

  it('orchestration — 절이 spec §5의 순서로 놓인다', () => {
    const order = [
      '## Check the model table first',
      '## Roles',
      '## Choosing a sub',
      '## Splitting and running in parallel',
      '## The instruction',
      '## Reviewers',
      '## Review procedure',
      '## Escalating to the user',
      '## Recording how a model did',
    ].map((h) => md.indexOf(`\n${h}\n`));
    for (let i = 0; i < order.length; i++) {
      assert.ok(order[i] > 0, `절 ${i}이 없다`);
      if (i > 0) assert.ok(order[i] > order[i - 1], `절 ${i}의 순서가 틀리다`);
    }
  });

  describe('orchestration — 소절마다 규칙이 빠지지 않는다', () => {
    it('§5-0·§2-2·§2-3 모델표 확인과 채우기', () => {
      const s = section(md, '## Check the model table first');
      const refreshStart = s.indexOf('- If the table was last refreshed seven days ago or more');
      assert.ok(refreshStart >= 0, '7일 갱신 항목이 없다');
      const refreshEnd = s.indexOf('\n- Otherwise,', refreshStart);
      assert.ok(refreshEnd > refreshStart);
      const refreshBullet = flat(s.slice(refreshStart, refreshEnd));
      has(
        refreshBullet,
        'the oldest date shown anywhere in `agent models`, beside the model rows and under `비고` at the bottom',
        'a full refresh writes every model on the same day, so the oldest date is the last full refresh; a day on which only one new model was written does not count',
      );
      has(
        s,
        'Do this before anything else, every time you open this skill.',
        'Run `agent models`.',
        // 7일 지난 표는 전체를 다시 받고, 아니면 비고 없는 '표에 없음'만 채운다.
        'seven days ago or more',
        'write every model again',
        'fill only the models marked `표에 없음` that have no note',
        'leave its scores blank and go on',
        // 등급 없음 모델은 모델마다 하나씩 질문 창(없으면 대화 글)으로 지수·가격을 실어 묻고 --tier로 적는다
        'After filling scores, if any model reads `등급 없음`, ask the user its tier — one question per model',
        "using your harness's question tool (a tool that shows choices), or in chat waiting for the reply when your harness has no such tool",
        'The choices are `frontier`, `smart`, `standard` and `light`, and the question tells the user to type `off` in the tool\'s free-text ("Other") field (the question tool takes at most four choices).',
        'When asking in chat, show all five (`frontier`, `smart`, `standard`, `light`, `off`).',
        "Put in each question that model's coding, reasoning and agent index and its input and output price per million tokens.",
        "Write the user's answer with `agent models set <id> --tier <tier>`.",
        'Never guess a tier yourself.',
        // 출처
        'https://llm-stats.com/leaderboards/llm-leaderboard',
        'read them as an order between models',
        // 조회 다섯 단계
        '`curl -sL https://llm-stats.com/leaderboards/llm-leaderboard`',
        'Do not use a page-reading tool',
        'turn every `\\"` into `"`, then find `{"model_id":"<model id>"`',
        'That model\'s record ends just before the next `{"model_id":"`.',
        'Read values only inside that span',
        '`index_code` is coding, `index_reasoning` is reasoning, `index_agents` is agent',
        'Do not write a value that is `null`.',
        'drop the suffix and search again',
        // 적는 법 — 무엇을 적고 언제 다시 찾는지만 남기고 명령 규칙은 agentbridge-cli를 가리킨다
        'Write through `agent models set` — its flags and value rules are in the `agentbridge-cli` skill. Never edit the file.',
        'For the model id, use the name exactly as `agent models` shows it',
        'If the source does not have the model, write no scores — it stays `표에 없음` — and say so in the note.',
        'If the source lacks a price or has only one of input and output, do not write a price; say so in the note.',
        'A note is for what saves the next lookup, such as why a score or price is blank; once noted, do not look that model up again until the seven-day refresh.',
      );
      for (let n = 1; n <= 5; n++) assert.ok(s.includes(`\n${n}. `), `조회 ${n}단계가 없다`);
    });

    it('§5-1 역할', () => {
      has(
        section(md, '## Roles'),
        'architecture decisions',
        'implementation that follows a plan',
        "Do not fix a sub's result yourself. Send it back as findings.",
      );
    });

    it('§5-2 서브 고르기', () => {
      const s = section(md, '## Choosing a sub');
      // 역할표 아홉 줄 전부 (spec §5-2 순서)
      const tableLines = s
        .split('\n')
        .map((l) => l.trim())
        .filter((l) => l.startsWith('|'));
      assert.deepEqual(tableLines.slice(0, 2), ['| Role | Tier |', '| --- | --- |']);
      const roleRows = tableLines.slice(2);
      assert.equal(roleRows.length, 7);
      assert.deepEqual(roleRows, [
        '| Implementation touching one or two files with a clear spec, mechanical work | `light` |',
        '| Other implementation, multi-file integration, research, exhaustive checks, measurements | `standard` |',
        '| Implementation that takes design judgment | `smart` |',
        '| Review or re-review: mechanical diff | `light` |',
        '| Review or re-review: diff that takes judgment (neither mechanical nor large or risky) | `standard` |',
        '| Review or re-review: large or risky diff (money, permissions, migrations, concurrency, deletion, security) | `smart` |',
        '| Plan review before work starts, final whole review | `frontier` |',
      ]);
      has(
        s,
        // 축 셋
        'Work that takes judgment — implementation mixed with planning, review or design: reasoning.',
        'Long work with heavy tool use — exhaustive checks, measurements, implementation across many files: agent.',
        'Mechanical work: coding and price.',
        // 순서·가격·평가
        'go by the order',
        'price decides',
        'the cases in the sub evaluation memory',
        // off 금지
        'never choose an `off` model in any case, and never offer it as a candidate in the role table or in a question to the user',
        // 재검토 등급은 수정 diff의 성격, 실패했을 때만 한 등급 올림
        "A re-review takes its tier the same way, from the nature of that fix diff — not from the implementer's tier.",
        'Go one tier up only when the same work has failed once',
        // frontier는 쓰기 전에 후보 지수·가격을 실어 묻는다
        'Always ask the user before using `frontier` — even when the role table says `frontier` — whether to use `frontier` or `smart`',
        'Include in the question each candidate model from both tiers with its coding, reasoning and agent index and its input and output price per million tokens.',
        // effort는 넘기지 않는다
        "Effort: do not pass `--effort`. Pass `--model` only; the sub runs at that harness and model's own default effort.",
        'Set how hard the work is through the tier, not the effort.',
        // 제조사는 모델로
        'Do not infer the vendor from the harness name — agy runs Claude models.',
        // 메인이 검수하면 다른 제조사 구현자
        'Prefer a model from a vendor other than yours; failing that, a model other than yours.',
        'Do not pile the work onto one harness.',
        // 맡길 때마다 남은 사용량을 새로 확인하고, 그 확인의 값만 쓴다
        '### Remaining usage — check it before every hand-off',
        'Right before each `agent start` and each `agent send`, run `agent models --harness <harness>` for the harness you are about to use.',
        'No hand-off goes out without that run in front of it.',
        'Decide and report from that run only. A number you read earlier in the conversation is out of date',
        "When you tell the user how much a harness has left, copy that run's line as printed. Never say a harness is at 100% or has plenty left without it.",
        // 남은 사용량과 한도로 멈춘 서브의 재선택
        'Do not choose a harness that does not have enough left to finish the work.',
        "When a sub stops on a usage limit (`agent read <name> --screen` shows it), do not wait for that harness's next reset — choose again from another harness.",
      );
    });

    it('§5-3 나누기와 병렬', () => {
      has(
        section(md, '## Splitting and running in parallel'),
        'Run tasks in parallel when the files they write do not overlap, and in sequence when they do.',
        'Finish shared groundwork (interfaces, migrations) first',
        'three or four in parallel',
        // 대기 — 하나가 끝나거나 멈추면 깨고, 처리한 뒤 다시 건다
        'Right after starting subs, put the wait in the background: `agent check --wait`.',
        'It wakes when any one sub finishes, or stalls for 60 seconds without a done signal.',
        'When it wakes, deal with that sub and put the wait back.',
        'Do not wrap it in a loop that runs until every sub is done',
        'Do other work in the meantime.',
        // 커밋 뒤 의존 작업
        'starts only after you have merged the earlier result and committed it',
        'changes that are merged but not committed are not in it',
      );
    });

    it('§5-4 지시문', () => {
      has(
        section(md, '## The instruction'),
        // 칸
        'one line on where this task sits in the whole',
        'the files it owns',
        'acceptance criteria',
        'the scope boundary',
        // git
        'An `--isolate` sub commits its work.',
        'A sub without `--isolate` runs no git commands.',
        // 시험 목록 A/B — 단일 서브는 전체 시험까지 돌리고, 병렬 서브는 가벼운 목록 A만 돌린다
        'List A — the sub runs it.',
        'List B — you run it after merging.',
        'With a single sub, leave List B empty — that sub runs the full suite itself.',
        'When several subs edit code in parallel, each sub runs only its light List A (the fast tests its own change touches), and the full suite goes in List B so you run it once after merging all of them.',
        'under the machine lock',
        'A failure caused by the environment is reported, not worked around.',
        // 서브의 서브 금지
        "The sub starts no subagents of its own — neither AgentBridge subs nor its harness's built-in subagent tool.",
        // 질문과 멈춤
        'asks them all at once',
        'it stops and reports',
        // 보고는 마지막 답에
        'DONE / DONE_WITH_CONCERNS / NEEDS_CONTEXT / BLOCKED',
        "The report is the sub's last reply, not a file",
        // gitignore 자료는 절대 경로
        'give its absolute path in the main folder',
      );
    });

    it('§5-5 검토자', () => {
      has(
        section(md, '## Reviewers'),
        'That self-check does not replace review.',
        // 검토자 조건
        "the reviewer's tier is the review tier in the 'Choosing a sub' role table — the nature of the diff.",
        'a model from another vendor, then another model from the same vendor, then a new session of the same model',
        // 단계마다 검토 서브 하나 — 기계적 작업도 light로 검토한다
        'One review sub per stage. Do not skip mechanical work — review it on `light`.',
        'In the plan review you wrote the plan, so you count as the implementer when choosing the reviewer.',
        'Review the plan again only when the review changed it substantially.',
        // 검토 단위는 병렬 묶음 — 모두 합치고 커밋한 뒤 합친 diff 하나로 한 번 한다
        'The unit of review is the parallel batch.',
        'When several implementation subs ran in parallel, put one review sub on the batch, not one per sub; when a single sub ran, put one on that sub.',
        'Review a batch once on the single merged diff, after merging and committing all of the batch.',
        // 마지막 전체 리뷰만 사용자가 쓰는 하니스마다 하나 — 못 쓰는 하니스만큼 줄이고 다른 하니스에서 채우지 않는다
        'Only the final whole review can have multiple reviewers: one per harness the user uses',
        'reduce the number of reviewers by that many — never fill its place from the remaining harnesses',
        // 독립
        "The reviewers of the final whole review do not see each other's results.",
        'Do not have them debate.',
        // 합치기
        'keep a finding that only one reviewer made',
        // 재확인 — 건수와 상관없이 메인이 직접 한다
        'Re-check the findings yourself, against the code, however many there are.',
        "Do not hand the re-check to a sub: whether a finding holds turns on the spec's decisions, the interfaces earlier tasks fixed and the verdicts already given, and that context is yours.",
        'The verdict is yours too.',
        'treat the implementer\'s report as unverified claims',
      );
    });

    it('§5-6 검수 절차 — 열세 단계', () => {
      const s = section(md, '## Review procedure');
      const expectedSteps = [
        '1. Before handing off:',
        '2. When a report arrives:',
        '3. Merging:',
        '4. Scope:',
        '5. Against the spec:',
        '6. Tests:',
        '7. Quality:',
        '8. In a risk area,',
        '9. Verdict:',
        '10. Fixes:',
        '11. Final whole review:',
        '12. Closing:',
        '13. Ledger:',
      ];
      for (let i = 0; i < expectedSteps.length; i++) {
        const at = s.indexOf(`\n${expectedSteps[i]}`);
        assert.ok(at >= 0, `${expectedSteps[i]} 단계가 없다`);
        if (i > 0) {
          assert.ok(at > s.indexOf(`\n${expectedSteps[i - 1]}`), `${expectedSteps[i]} 순서가 틀리다`);
        }
      }
      assert.ok(!s.includes('\n14. '));
      has(
        s,
        'write down the base commit',
        // 1단계: 단계마다 떠 있는 서브를 보고 필요 없는 것을 닫는다
        "Then run `agent list`, look at every sub still open, and close the ones this stage does not need. Keep only implementation subs whose batch's review and fixes are not done yet, and subs whose report you have not received yet.",
        'Never send the same model back with nothing changed.',
        // 3단계: 합치고 커밋한 뒤 통합 시험·목록 B를 돌리고 묶음 검토
        "merge the implementation sub's result with `agent merge` and commit it (for a parallel batch, merge all of the batch and commit)",
        "After merging, run the integration tests and List B once, then run the batch review ('Reviewers') on that merged diff.",
        "Keep the implementation subs open until that batch's review and fixes are done.",
        'A change to a file off the list is a finding in itself.',
        'implemented, partial or missing',
        // 6단계: 메인은 목록 A를 다시 돌리지 않고 구현자 보고의 시험 출력을 본다
        "read the test output in the implementer's report as the evidence (do not rerun List A yourself — you run the full suite once after merging)",
        'the same pattern',
        // 8단계: 위험 영역은 검토 서브 하나에게 관점을 준다
        'In a risk area, give the review sub the viewpoint of an attacker and of someone causing an outage.',
        // 9단계: 치명은 다음 묶음이나 마지막 리뷰로 넘어가지 않음
        'critical — not moving on to the next batch or the final review until fixed',
        // 9단계: 경미는 고칠지 판정하고, 안 고치는 것은 '허락 대기'로 적고 멈추지 않는다 (0.11.0 spec/02 §5.2)
        'minor — you rule whether to fix it; a finding that is not needed is not fixed.',
        'Minor findings alone never open a fix round.',
        "A minor you rule not to fix goes in the ledger as 'awaiting permission', with the finding, its file:line grounds and why you are not fixing it; then carry on without stopping.",
        "A verdict that rejects a reviewer's critical or important finding as wrong is asked of the user on the spot.",
        // 11단계: 수정 묶음을 보내기 전에 '허락 대기'를 한 번에 묻는다
        "before sending the fix bundle, ask the user about every finding marked 'awaiting permission', all at once.",
        // 10단계: 원래 구현 서브에 agent send, 회차마다 수정 diff 재검토, 3회까지
        'bundle the findings and send them to the original implementation sub with `agent send`',
        'Only when that sub is gone or stopped on a usage limit, start a new sub from the committed merge.',
        'At most three rounds; findings left after round 3 go by',
        // 11단계: 무거운 시험은 수정이 다 끝난 뒤 한 번
        'Heavy tests (the whole suite, model or machine tests) run once, after all fixes are in. A fix after that reruns only the tests that failed.',
        // 11단계: 사용자가 쓰는 하니스마다 하나인 검토자
        "hand the reviewers — one per harness the user uses ('Reviewers') — the ledger's deferred findings and verdicts",
        're-review happens once',
        // 12단계: 끝난 서브는 그때마다 닫는다
        'close each sub as soon as its part is over, with `agent close <name>` — an implementation sub once its batch\'s review and fixes, re-review included, are done, a review sub once you have read its report and ruled, a stalled sub once you decide not to hand it more work, and a sub whose result is not merged — one you only read, such as a mockup or research, or an implementation you dropped or handed to another sub — once you decide to use or drop its result.',
        'Do not save the closing for the end of the round.',
        // 13단계: 계획별 장부 위치·첫 줄·실시간 기록·열었거나 압축된 뒤 복원·보고 뒤 삭제
        '13. Ledger: one file per plan at `<AGENTBRIDGE_WS_DIR>/orchestration/<plan file name>.md` (under `~/agentbridge/workspaces/<workspace>/`).',
        'The first line holds the plan file path and the base commit.',
        'Write each event as it happens: starting a sub (name, harness, model, effort, task), receiving a report (state, commit), merging (commit and full-suite test result), verdicts (what, why, and what it costs if wrong), fix rounds, deferred findings, and user decisions.',
        "After opening this skill or after your context was compacted, read that plan's ledger first, trust the ledger and `git log` over your own memory, and never hand off finished work again.",
        // 폴더엔 장부만, 삭제는 마지막 전체 리뷰와 수정까지 끝난 뒤
        'The folder holds ledgers only — keep anything else (review transcripts and the like) out of it.',
        "Delete the ledger only once the final whole review and its fixes are done, no finding is left 'awaiting permission', and the orchestration is over, after reporting the list of verdicts to the user.",
      );
    });

    it('§5-7 사람에게 올리기', () => {
      has(
        section(md, '## Escalating to the user'),
        'Stop and ask before anything irreversible, anything touching security, any side effect outside the workspace (merging a branch, pushing, publishing)',
        // 사용자가 정하지 않은 규칙은 메인이 정하지 않고 묻는다
        'When a rule the user has not set becomes necessary, do not set it yourself — ask.',
        'What you decide stops at applying rules that are already set.',
        'do not decide — ask',
        'report every verdict you gave on the user\'s behalf',
        // 묻는 판결 둘을 더하고, 단계마다 짧게 보고한다
        "any verdict that changes the spec or behavior the user set, and any verdict that rejects a reviewer's important or critical finding",
        'Report briefly at each stage — after the plan review, after merging each batch, after the final whole review',
        'When there is nothing to ask, carry on without waiting.',
        "Of the choices a sub lists in its report, raise to the user the ones that fall under 'stop and ask' above.",
      );
    });

    it('§4 서브 평가 기록', () => {
      has(
        section(md, '## Recording how a model did'),
        // 제안 조건 셋은 옛 문구 그대로다.
        'you ran the same work on another model or effort and can compare them',
        'the same model and effort showed the same tendency a second time',
        "the user judged the sub's result in words about the model",
        'One result on its own is not an evaluation.',
        // 기억 하나
        '`--scope global --type feedback --name sub-evaluation`',
        'one section per harness and model',
        'The first time, `memory add`.',
        '`memory read sub-evaluation`, then `memory update` it with the whole body',
        // 상한과 사라진 모델
        '20,000 characters',
        'only for a harness whose list that lookup actually returned',
      );
    });
  });

  it('orchestration — 명령 사용법을 다시 싣지 않는다', () => {
    // 명령 목록과 agent models set 인자·값 규칙은 agentbridge-cli에만 있다.
    for (const cliOnly of [
      'agent list ',
      'Each line is the part after the run command.',
      'agent models set <model id>',
      '--coding',
      '--reasoning',
      '--agent',
      '--price',
      '<in>/<out>',
      '--note ""',
      'clears the note',
      'Only the fields you pass change',
      'changes only the given fields',
      'finite number',
      'zero is a value',
      'Zero is a value',
      'unknown flag',
      'Unknown flags',
      'flag given twice',
      'control character',
      'wrongly shaped',
      'unknown field',
    ]) {
      assert.ok(!text.includes(cliOnly), `명령 사용법이 남아 있다: ${cliOnly}`);
    }
  });
});

// 0.11.0 spec/02 §7 — 정리 스킬은 기억을 새 형식으로 다시 쓴다. 목차 예산은 없다.
describe('cleanup skill (0.11.0 spec/02 §7)', () => {
  const md = renderCleanupSkillMarkdown(OPTS);
  const text = flat(md);

  it('cleanup — 형식 다시 쓰기가 결정·검증에 있고, 목차 예산으로 기억을 줄이지 않는다', () => {
    const decide = text.slice(text.indexOf('### 3. Decide'), text.indexOf('### 4. Show the plan'));
    assert.ok(decide.includes('- **Rewrite** — the content holds, but the memory does not follow the format.'));
    assert.ok(decide.includes('`**Why:**` and `**How to apply:**`'));
    assert.ok(decide.includes('fix a type the migration\'s default mapping got wrong'));
    const verify = text.slice(text.indexOf('### 6. Verify'), text.indexOf('### 7. Finish'));
    assert.ok(verify.includes('`description` is one line of at most 150 characters'));
    assert.ok(!text.includes('9,000'));
  });

  it('cleanup — frontmatter의 이름과 발동 문구', () => {
    assert.ok(md.startsWith('---\nname: agentbridge-memory-cleanup\n'), md.slice(0, 80));
    const front = md.slice(0, md.indexOf('\n---\n', 4));
    for (const phrase of ['기억 정리해', '기억 최신화해', 'clean up memory']) assert.ok(front.includes(phrase), phrase);
  });

  it('cleanup — 백업에서 되돌리는 절과 저장소 경로 목록을 싣는다', () => {
    assert.ok(md.includes('## Restore'));
    assert.ok(md.includes('workspaces.json'));
  });

  it('cleanup — 첫 줄과 서브 평가 규칙', () => {
    const first = flat(bodyParagraphs(md)[0]);
    assert.ok(first.startsWith('Open the `agentbridge-cli` skill before this one'), first);
    const merge = text.slice(text.indexOf('- **Merge**'), text.indexOf('- **Move**'));
    assert.ok(merge.includes('the global `feedback` memory `sub-evaluation`'));
    assert.ok(merge.includes("fold older ones into that section's conclusion"));
    const apply = text.slice(text.indexOf('### 5. Apply'), text.indexOf('### 6. Verify'));
    assert.ok(apply.includes('except in `sub-evaluation`, where older cases are folded into the conclusion'));
  });
});

// 0.10.0 spec/02 §2 — 훅에서 뺀 것은 스킬이 정본이다.
describe('skill — turns·context 설명과 status', () => {
  const md = renderSkillMarkdown(OPTS);

  it('turns·context 설명, status가 스킬에 있다', () => {
    assert.ok(md.includes('### What `turns` and `context` hold'));
    assert.ok(md.includes('`turns` and `agent read` are not the same.'));
    assert.ok(md.includes('    status                        whether the wiring is alive'));
  });
});

// 0.11.0 spec/01 §6.1 — 훅의 매 턴 설명이 빠지면서 스킬로 옮긴 판단 규칙.
describe('agentbridge-cli 스킬 — 훅에서 옮긴 규칙 (0.11.0 spec/01 §6.1)', () => {
  const md = renderSkillMarkdown(OPTS);
  const when = flat(section(md, '## When to run what'));

  it('기본은 찾아본다 — 건너뛰는 경우는 셋뿐이다', () => {
    // 절 제목 바로 다음 문단이다.
    assert.match(when, /## When to run what Look by default\. Skip only these three:/);
    assert.ok(when.includes('Questions needing no fact from outside this conversation'));
    assert.ok(when.includes('A one-line translation, a wording fix, a one-line shell command, plain reformatting'));
    assert.ok(when.includes('Questions fully answered by what was already said in this conversation'));
  });

  it('기록을 확인하라면 명령부터, 도중에 방향이 이상하면 다시 찾는다', () => {
    assert.ok(when.includes('When the user tells you to check the conversation record, run the command first.'));
    assert.ok(when.includes('if the same error keeps coming back mid-task, or the direction feels wrong, look again then.'));
  });

  it('확인하지 않은 기억은 기록이라고 말한다', () => {
    assert.ok(when.includes('When a fact comes from long-term memory and you did not verify it this turn, say so.'));
  });
});
