// 정답(golden) 생성: 에이전트용 읽기 CLI(작업 4-2). 지금 TS 구현(packages/core dist의 agentCli)이 고정 저장소 장면에서 낸
// 표준 출력·표준 오류·종료 코드와 `memory read`가 남긴 읽기 기록을 crates/core/tests/golden/cli/ 에 쓴다.
// 먼저 `pnpm install --offline --frozen-lockfile && pnpm -r build`.
//
//   node scripts/golden/cli.mjs
//
// pnpm을 못 쓰는 곳에서는 AB_TS_ROOT(이미 빌드된 메인 폴더)를 준다. 출력은 이 스크립트가 있는 저장소에 쓴다.
//
// 시각은 `Date`를 고정 시각을 돌려주는 하위 클래스로 바꿔 `Date.now()`와 `new Date()`를 함께 고정한다. 목차 정렬이
// 코드 포인트 순과 `localeCompare`가 같게 나오는 기억 이름만 쓴다(기억 golden과 같은 규칙).
process.env.TZ = 'UTC';

import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const require = createRequire(import.meta.url);
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const outDir = path.join(root, 'crates/core/tests/golden/cli');
fs.mkdirSync(outDir, { recursive: true });

// ── 시각 고정 ──
const RealDate = Date;
const FIXED = '2026-01-02T03:04:05.000Z';
const fixedMs = RealDate.parse(FIXED);
globalThis.Date = class extends RealDate {
  constructor(...a) {
    if (a.length === 0) super(fixedMs);
    else super(...a);
  }
  static now() {
    return fixedMs;
  }
};

const tsRoot = process.env.AB_TS_ROOT ? path.resolve(process.env.AB_TS_ROOT) : root;
const dist = (p) => require(path.join(tsRoot, 'packages/core/dist', p));
const { readContext, readTurns, readMemory, readMemoryDoc } = dist('agentCli/read.js');
const { resolveProjectProfileId } = dist('gitRemote.js');
const { getGlobalDir, profileDocsDir } = dist('globalPaths.js');

const WS_ID = 'ws-golden';
const REPO = '/ab-golden/no-such-repo';

// ── 장면 재료 ──
const ts = (n) => `2026-01-01T00:${String(n).padStart(2, '0')}:00.000Z`;

const ir = {
  contextId: 'ctx-golden',
  meta: { createdAt: ts(0), updatedAt: ts(30), lastModel: 'claude', workspacePath: REPO },
  intent: { goal: 'CLI 출력을 Rust로 옮긴다', role: '이식 담당', constraints: ['TS와 같은 문구', '새 의존 없음'] },
  decisions: Array.from({ length: 12 }, (_, i) => ({
    topic: i % 4 === 3 ? '' : `주제 ${i + 1}`,
    choice: `선택 ${i + 1}`,
    ...(i % 2 === 0 ? { rationale: `이유 ${i + 1}` } : {}),
  })),
  files: Array.from({ length: 17 }, (_, i) => ({
    path: `src/file${i + 1}.ts`,
    status: ['modified', 'created', 'deleted', 'read'][i % 4],
    ...(i % 3 === 0 ? { summary: `요약 ${i + 1}` } : {}),
  })),
  commands: Array.from({ length: 12 }, (_, i) => ({
    cmd: `cmd-${i + 1} --flag`,
    ...(i % 3 === 0 ? { exitCode: i % 2 } : {}),
    ...(i % 2 === 1 ? { summary: `명령 요약 ${i + 1}` } : {}),
  })),
  tests: Array.from({ length: 7 }, (_, i) => ({
    name: `test ${i + 1}`,
    status: ['passed', 'failed', 'pending', 'skipped'][i % 4],
    ...(i % 4 === 1 ? { failureSummary: `실패 ${i + 1}` } : {}),
  })),
  pending: Array.from({ length: 7 }, (_, i) => ({
    task: `할 일 ${i + 1}`,
    ...(i % 2 === 0 ? { blockers: [`막힘 ${i + 1}a`, `막힘 ${i + 1}b`] } : {}),
    ...(i % 3 === 0 ? { nextStep: `다음 ${i + 1}` } : {}),
  })),
};
const irEmptySections = {
  contextId: 'ctx-empty',
  meta: { createdAt: ts(0), updatedAt: ts(5), lastModel: 'codex', workspacePath: REPO },
  intent: { goal: '' },
  decisions: [],
  files: [],
  commands: [],
  tests: [],
  pending: [],
};

const MODELS = ['claude', 'codex', 'agy'];
const turn = (n) => {
  const user = n === 2 ? '여러 줄\n질문이다\n' : `질문 ${n}`;
  const assistantBody = n === 3 ? '' : `답변 ${n}\n둘째 줄 ${n}`;
  return {
    id: `turn-${n}`,
    workspaceId: WS_ID,
    sessionId: 's1',
    model: MODELS[n % 3],
    startedAt: ts(n),
    completedAt: ts(n + 1),
    user,
    userBytes: Buffer.byteLength(user),
    assistantBody,
    assistantBodyBytes: Buffer.byteLength(assistantBody),
    toolCalls:
      n % 2 === 0
        ? [
            { tool: 'Bash', arg: `ls ${n}`, summary: '요약' },
            { tool: 'Read', arg: '' },
          ]
        : [],
  };
};
const lines = (...v) => v.map((x) => JSON.stringify(x) + '\n').join('');
const SNAP = 'archive/compressed_2026-01-01T00-00-00-000Z.jsonl';
const snapshotFile = lines({ type: 'ir_snapshot', archivedAt: ts(20), ir: irEmptySections }, turn(1), turn(2), turn(3), turn(4));

const mem = (name, description, type, body, pinned) =>
  `---\nname: ${name}\ndescription: ${description}\nmetadata:\n  type: ${type}\n${pinned ? '  pinned: true\n' : ''}---\n\n${body}\n`;

const projectKey = await resolveProjectProfileId(REPO);
const globalDir = getGlobalDir('<root>');
const relGlobalDocs = path.relative('<root>', profileDocsDir(globalDir, 'default', 'global'));
const relProjectDocs = path.relative('<root>', profileDocsDir(globalDir, projectKey, 'project'));

const memoryFiles = {
  [`${relGlobalDocs}/feedback-style.md`]: mem('feedback-style', '설명은 쉬운 말로', 'feedback', '첫 줄\n\n셋째 줄(둘째는 빈 줄)\n  들여쓴 줄', true),
  [`${relGlobalDocs}/ref-links.md`]: mem('ref-links', '자주 여는 링크', 'reference', '링크 모음', false),
  [`${relGlobalDocs}/user-role.md`]: mem('user-role', '사용자 역할', 'user', '개발자', false),
  [`${relProjectDocs}/deploy-notes.md`]: mem('deploy-notes', '배포 메모', 'reference', '배포 전 확인\n- 하나\n- 둘', true),
  [`${relProjectDocs}/release-flow.md`]: mem('release-flow', '발행 순서', 'project', '1. 태그\n2. 발행', false),
};

const wsJson = (extra = {}) =>
  JSON.stringify(
    {
      workspaceId: WS_ID,
      title: 'golden',
      createdAt: ts(0),
      updatedAt: ts(0),
      workspacePath: REPO,
      sessions: [{ sessionId: 's1', model: 'claude', modelSessionId: null, createdAt: ts(0), closedAt: null }],
      primarySessionId: 's1',
      compactionInProgress: null,
      ...extra,
    },
    null,
    2,
  ) + '\n';

const wsRel = `workspaces/${WS_ID}`;
const scenes = [
  {
    name: 'full',
    files: {
      [`${wsRel}/workspace.json`]: wsJson(),
      [`${wsRel}/ir.json`]: JSON.stringify(ir, null, 2),
      [`${wsRel}/turns.jsonl`]: lines(turn(5), turn(6), turn(7)),
      [`${wsRel}/${SNAP}`]: snapshotFile,
      ...memoryFiles,
    },
  },
  {
    name: 'no-pending',
    files: {
      [`${wsRel}/workspace.json`]: wsJson(),
      [`${wsRel}/ir.json`]: JSON.stringify(irEmptySections, null, 2),
      [`${wsRel}/turns.jsonl`]: '',
    },
  },
  { name: 'empty', files: { [`${wsRel}/workspace.json`]: wsJson() } },
  {
    // 정답이 TS 그대로가 아니다: 요약이 없고 스냅샷만 있을 때 TS는 '저장된 작업 상태가 없다'를 내지만 Rust는 스냅샷의 요약을
    // 보인다(spec/03 5.3절 `context.get`의 irSource 'snapshot'). README의 예외 목록.
    name: 'snapshot-only',
    files: {
      [`${wsRel}/workspace.json`]: wsJson(),
      [`${wsRel}/${SNAP}`]: snapshotFile,
    },
  },
  {
    name: 'no-project-side',
    files: { [`${wsRel}/workspace.json`]: wsJson({ workspacePath: '' }), ...memoryFiles },
  },
];

const argvCases = [
  ['context'],
  ['turns'],
  ['turns', '--last', '5'],
  ['turns', '--last', '1'],
  ['turns', '--last', '99'],
  ['turns', '--last', '0'],
  ['turns', '--last', 'abc'],
  ['turns', '--last'],
  ['memory', 'global'],
  ['memory', 'global', '--full'],
  ['memory', 'project'],
  ['memory', 'project', '--full'],
  ['memory', 'read', 'feedback-style'],
  ['memory', 'read', 'release-flow'],
  ['memory', 'read', 'user-role'],
  ['memory', 'read', 'nothing-here'],
  ['memory', 'read'],
  ['memory', 'read', '--full'],
];

// bin/agentbridge.js의 dispatch 중 이 작업이 옮기는 명령. 입력 오류는 `fail`(표준 오류 + 종료 코드 2)이다.
class Fail extends Error {}
const fail = (m) => {
  throw new Fail(m);
};
function intOption(args, name, fallback) {
  const i = args.indexOf(name);
  if (i === -1) return fallback;
  const n = Number(args[i + 1]);
  if (!Number.isInteger(n) || n <= 0) fail(name + '에는 1 이상의 정수가 온다');
  return n;
}
async function dispatch(argv, wsDir, storageRoot) {
  const [cmd, ...args] = argv;
  if (cmd === 'context') return readContext(wsDir);
  if (cmd === 'turns') return readTurns(wsDir, intOption(args, '--last', 3));
  const sub = args[0];
  if (sub === 'global' || sub === 'project') return readMemory(storageRoot, wsDir, sub, args.includes('--full'));
  if (sub === 'read') {
    const name = args[1];
    if (!name || name.startsWith('--')) fail('memory read에는 기억 이름이 온다');
    return readMemoryDoc(storageRoot, wsDir, name);
  }
  throw new Error('unreachable');
}

const result = { fixedAt: FIXED, workspaceId: WS_ID, workspacePath: REPO, projectKey, scenes: [] };
const sceneInputs = { workspaceId: WS_ID, workspacePath: REPO, projectKey, scenes: [] };
for (const scene of scenes) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'ab-golden-cli-'));
  const storageRoot = path.join(home, 'agentbridge');
  for (const [rel, text] of Object.entries(scene.files)) {
    const f = path.join(storageRoot, rel);
    fs.mkdirSync(path.dirname(f), { recursive: true });
    fs.writeFileSync(f, text);
  }
  const wsDir = path.join(storageRoot, wsRel);
  const cases = [];
  for (const argv of argvCases) {
    let stdout = '';
    let stderr = '';
    let exitCode = 0;
    try {
      stdout = (await dispatch(argv, wsDir, storageRoot)) + '\n';
    } catch (e) {
      if (!(e instanceof Fail)) throw e;
      stderr = `agentbridge: ${e.message}\n`;
      exitCode = 2;
    }
    cases.push({ argv, stdout, stderr, exitCode });
  }
  const readsFile = path.join(storageRoot, 'global/memory-reads.jsonl');
  result.scenes.push({
    name: scene.name,
    cases,
    memoryReads: fs.existsSync(readsFile) ? fs.readFileSync(readsFile, 'utf8') : null,
  });
  sceneInputs.scenes.push({ name: scene.name, files: scene.files });
  fs.rmSync(home, { recursive: true, force: true });
}

const write = (name, value) => fs.writeFileSync(path.join(outDir, name), JSON.stringify(value, null, 2) + '\n');
write('scenes.json', sceneInputs);
write('expected.json', result);
console.log(`쓴 곳: ${outDir} (장면 ${scenes.length}개, 명령 ${argvCases.length}개씩)`);
