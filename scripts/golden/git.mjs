// 서브에이전트·git 순수 함수의 정답(B4-1). TS 구현(packages/core/dist)으로 만든다.
// 입력은 모두 이 파일에 고정되어 있고 시각·UUID·pid를 쓰지 않는다.
// 결과: crates/core/tests/golden/git/*.json
import { mkdir, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));
const tsRoot = process.env.AB_TS_ROOT || root;
const load = (p) => import(pathToFileURL(resolve(tsRoot, 'packages/core/dist/agent', p)));
const { BRIDGE_NAMES, issueBridgeName } = await load('bridgeNames.js');
const { buildIsolationPreamble } = await load('subEnvironment.js');
const { renderReceipt, planRoundCleanup } = await load('cleanup.js');
const { renderMerge, truncatePatch } = await load('diffMerge.js');

const out = new URL('../../crates/core/tests/golden/git/', import.meta.url);
await mkdir(out, { recursive: true });
const save = (name, v) => writeFile(new URL(name, out), JSON.stringify(v, null, 2) + '\n');

// ─── 이름 ───
const all = [...BRIDGE_NAMES];
const issueCases = [
  { live: [], folders: [], branches: [], usage: [] },
  { live: ['golden-gate'], folders: ['london-bridge'], branches: ['tower-bridge'], usage: [] },
  // 앞 둘은 쓴 적이 있고 비어 있다 → 안 쓴 것부터
  { live: [], folders: [], branches: [], usage: [{ name: 'golden-gate', lastUsedAt: 5 }, { name: 'london-bridge', lastUsedAt: 1 }] },
  // 전부 쓴 적이 있다 → 가장 오래된 것, 같은 이름은 최근 값, 같은 시각이면 풀 순서
  {
    live: ['brooklyn-bridge'], folders: [], branches: [],
    usage: all.map((name, i) => ({ name, lastUsedAt: 1000 + i }))
      .concat([{ name: 'golden-gate', lastUsedAt: 1 }, { name: 'golden-gate', lastUsedAt: 9999 }])
      .map((u) => (u.name === 'millau-viaduct' || u.name === 'charles-bridge' ? { ...u, lastUsedAt: 3 } : u)),
  },
  // 500개가 다 찼다 → 접미사
  { live: all, folders: [], branches: [], usage: [] },
  { live: all, folders: ['golden-gate-2'], branches: ['london-bridge-2'], usage: [] },
];
await save('names.json', all);
await save('issue.json', issueCases.map((c) => ({ ...c, issued: issueBridgeName(c) })));

// ─── 격리 안내문 ───
const missing = Array.from({ length: 13 }, (_, i) => `path-${i + 1}/`);
const preambles = [0, 2, 12, 13].map((n) => {
  const input = { parentPath: '/golden/repo', worktreePath: '/golden/ws/trees/golden-gate', missing: missing.slice(0, n) };
  return { ...input, text: buildIsolationPreamble(input) };
});
await save('preamble.json', preambles);

// ─── 영수증 ───
const base = { name: 'golden-gate', sealed: false, ok: true, remaining: [] };
const receipts = [
  { ...base, isolated: false },
  { ...base, isolated: true, changedFiles: 3, insertions: 10, deletions: 2, untracked: 1, recoverySha: 'abc123', sealed: true },
  { ...base, isolated: true, changedFiles: 0, insertions: 0, deletions: 0, untracked: 0, recoverySha: 'def456' },
  { ...base, isolated: true },
  { ...base, isolated: true, changedFiles: 1, insertions: 1, deletions: 0, untracked: 0, recoverySha: 'aaa111', ok: false, failedAt: 'branch', error: '브랜치를 지울 수 없다', remaining: ['branch', 'record'] },
  { ...base, isolated: false, ok: false, failedAt: 'record', error: 'EACCES', remaining: ['record'] },
];
await save('receipts.json', receipts.map((r) => ({ receipt: r, text: renderReceipt(r) })));

// ─── 머지 출력 ───
const merges = [
  { applied: false, files: [], conflicts: [], reason: 'not-isolated' },
  { applied: false, files: [], conflicts: [], reason: 'no-changes' },
  { applied: true, files: ['a.txt', '폴더/b.txt'], conflicts: [] },
  { applied: false, files: ['a.txt'], conflicts: ['a.txt'], reason: 'conflict', error: 'git apply 실패' },
  { applied: false, files: ['a.txt'], conflicts: [], reason: 'conflict', error: 'git apply --check 실패 — fatal: 원문' },
];
await save('merge.json', merges.map((r) => ({ result: r, text: renderMerge('golden-gate', r) })));

// ─── 패치 자르기 ───
const file = (name, body) => `diff --git a/${name} b/${name}\n--- a/${name}\n+++ b/${name}\n@@ -1 +1 @@\n${body}`;
const patch = [file('a.txt', '-x\n+y'), file('한글.txt', '-가\n+나나나나'), file('c.txt', '-1\n+2')].join('\n') + '\n';
const truncates = [10_000, 60, 120, 5].map((limit) => ({ input: patch, limit, ...truncatePatch(patch, limit) }));
await save('truncate.json', truncates);

// ─── 라운드 정리 ───
const c = (sessionId, extra = {}) => ({ sessionId, name: `n-${sessionId}`, ...extra });
const rounds = [
  [],
  [c('a'), c('b')],
  [c('a', { mergedAt: '2026-01-02T00:00:00.000Z' }), c('b', { mergedAt: '2026-01-03T00:00:00.000Z' }), c('c')],
  [c('a', { mergedAt: '2026-01-03T00:00:00.000Z', roundKeptAt: '2026-01-04T00:00:00.000Z' }), c('b', { mergedAt: '2026-01-02T00:00:00.000Z' }), c('d', { cleanedAt: '2026-01-01T00:00:00.000Z' })],
  [c('a', { mergedAt: '2026-01-02T00:00:00.000Z' }), c('b', { mergedAt: '2026-01-02T00:00:00.000Z' })],
].map((children) => {
  const plan = planRoundCleanup(children);
  return { children, remove: plan.remove.map((x) => x.sessionId), keep: plan.keep?.sessionId ?? null };
});
await save('round.json', rounds);
