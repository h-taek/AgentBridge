// 턴 기록 정답 생성(plan 3.2절). TS `packages/core/dist`의 transcript 리더·CaptureSession으로
// `apps/extension/test/fixtures/transcript`의 입력을 돌려 `crates/core/tests/golden/transcript/`에 쓴다.
//
// 돌리기: worktree에서 `pnpm install --offline --frozen-lockfile && pnpm -r build` 뒤
//   node scripts/golden/transcript.mjs
// codex 샌드박스처럼 pnpm을 못 쓰면 AB_TS_ROOT(이미 빌드된 메인 폴더)를 준다.
import { createRequire } from 'node:module';
import { mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const tsRoot = process.env.AB_TS_ROOT || root;
const require = createRequire(import.meta.url);
const core = require(join(tsRoot, 'packages/core/dist/index.js'));

// 시각 고정: Date.now와 new Date()를 함께 고정한다(출력에 시각이 실리지 않지만 규칙대로).
const FIXED = '2026-01-02T03:04:05.000Z';
const RealDate = Date;
globalThis.Date = class extends RealDate {
  constructor(...args) {
    super(...(args.length ? args : [FIXED]));
  }
  static now() {
    return new RealDate(FIXED).getTime();
  }
};

const fixturesDir = join(root, 'apps/extension/test/fixtures/transcript');
const outDir = join(root, 'crates/core/tests/golden/transcript');
mkdirSync(outDir, { recursive: true });

const WORKSPACE_ID = 'w1';
const SESSION_ID = 's1';
const DETAILS = ['full', 'compact', 'minimal'];
const consumers = { claude: core.claudeConsume, codex: core.codexConsume, agy: core.agyConsume };

// 늘인 입력: 본문 자리(TEXT_KEYS)의 문자열을 STRETCH번 되풀이해 상한(사용자 8KB, 답변 상세도, 도구 인자 500자,
// 도구 결과 요약 200자)을 넘긴다. Rust 시험이 같은 규칙으로 늘인다.
const STRETCH = 1200;
const TEXT_KEYS = new Set(['content', 'text', 'output', 'arguments']);
function stretch(v, key) {
  if (typeof v === 'string') return TEXT_KEYS.has(key) ? v.repeat(STRETCH) : v;
  if (Array.isArray(v)) return v.map((x) => stretch(x, key));
  if (v && typeof v === 'object') {
    const o = {};
    for (const [k, x] of Object.entries(v)) o[k] = stretch(x, k);
    return o;
  }
  return v;
}

const clone = (v) => JSON.parse(JSON.stringify(v));

for (const file of readdirSync(fixturesDir).filter((f) => f.endsWith('.jsonl')).sort()) {
  const model = file.split('-')[0];
  const consume = consumers[model];
  const text = readFileSync(join(fixturesDir, file), 'utf8');
  const records = text.split('\n').filter(Boolean).map((l) => JSON.parse(l));
  const stretched = records.map((r) => stretch(r, ''));

  // 1) 한 번에 읽기: 상세도 셋 × 완료 신호 유무, 원본·늘인 입력. 미완 꼬리는 finalizeCarry로 본다.
  const whole = [];
  for (const input of ['fixture', 'stretched']) {
    for (const detail of DETAILS) {
      for (const turnClosed of [false, true]) {
        const ctx = { workspaceId: WORKSPACE_ID, sessionId: SESSION_ID, detail, turnClosed };
        const recs = clone(input === 'fixture' ? records : stretched);
        const r = consume(recs, { open: null, turnIndex: 0 }, ctx);
        const out = clone(r);
        whole.push({
          input,
          detail,
          turnClosed,
          turns: out.turns,
          carry: out.carry,
          consumed: out.consumed,
          finalized: core.finalizeCarry(r.carry, model, ctx),
        });
      }
    }
  }

  // 2) 나눠 읽기: k번째에서 끊고 carry를 넘겨 이어 읽는다(증분 호출).
  const split = [];
  for (let k = 0; k <= records.length; k++) {
    for (const turnClosed of [false, true]) {
      const ctx = { workspaceId: WORKSPACE_ID, sessionId: SESSION_ID, detail: 'compact', turnClosed };
      const a = consume(clone(records.slice(0, k)), { open: null, turnIndex: 0 }, ctx);
      const first = clone(a);
      const b = consume(clone(records.slice(k)), a.carry, ctx);
      const second = clone(b);
      split.push({ at: k, turnClosed, first, second });
    }
  }

  // 3) 증분 읽기(CaptureSession.tick): 줄을 하나씩 더하며 다음 줄의 앞 절반(개행 없음)까지 쓴 뒤 tick.
  //    단계마다 turns.jsonl과 cursor 파일 바이트를 적는다. 마지막에 finalize 뒤 turns.jsonl을 적는다
  //    (finalize 뒤 cursor는 Rust가 꼬리 끝으로 옮기므로 적지 않는다 — README).
  const ticks = [];
  for (const turnClosed of [false, true]) {
    const dir = mkdtempSync(join(tmpdir(), 'ab-golden-'));
    try {
      const transcript = join(dir, 'transcript.jsonl');
      writeFileSync(transcript, '');
      const session = new core.CaptureSession({
        workspaceId: WORKSPACE_ID,
        workspaceRoot: dir,
        workspacePath: '/proj',
        sessionId: SESSION_ID,
        model,
        transcriptPath: transcript,
        getDetail: () => 'compact',
        scheduler: { events: { emit() {} }, checkAndRun: async () => {} },
      });
      const lines = text.split('\n').filter(Boolean);
      const steps = [];
      const read = (p) => {
        try {
          return readFileSync(p, 'utf8');
        } catch {
          return null;
        }
      };
      for (let k = 1; k <= lines.length; k++) {
        const next = k < lines.length ? lines[k] : '';
        const partial = next.slice(0, Math.floor(next.length / 2));
        const content = lines.slice(0, k).join('\n') + '\n' + partial;
        writeFileSync(transcript, content);
        await session.tick(turnClosed);
        steps.push({
          lines: k,
          partial: partial.length > 0,
          turns: read(join(dir, 'turns.jsonl')),
          cursors: read(join(dir, '.transcriptCursors.json')),
        });
      }
      await session.finalize();
      ticks.push({ turnClosed, steps, finalizedTurns: read(join(dir, 'turns.jsonl')) });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }

  const name = file.replace(/\.jsonl$/, '');
  writeFileSync(
    join(outDir, `${name}.json`),
    JSON.stringify({ fixture: file, model, stretch: STRETCH, whole, split, ticks }, null, 1) + '\n',
  );
  console.log(`${name}: whole ${whole.length}, split ${split.length}, ticks ${ticks.length}`);
}
