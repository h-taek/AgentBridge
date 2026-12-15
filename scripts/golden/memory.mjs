// 정답(golden) 생성: 장기 기억(작업 2-3). 지금 TS 구현(packages/core dist)이 낸 값을
// crates/core/tests/golden/memory/ 에 쓴다. 먼저 `pnpm install --offline --frozen-lockfile && pnpm -r build`.
//
//   node scripts/golden/memory.mjs
//
// 시각은 `Date`를 고정 시각을 돌려주는 하위 클래스로 바꿔 `Date.now()`와 `new Date()`를 함께 고정하고, 백업 폴더 이름이
// 지역 시각이라 TZ를 UTC로 둔다. 목차 정렬은 spec이 코드 포인트 순으로 정했으므로, TS `localeCompare`와 순서가 갈리는
// 이름은 장면에서 빼고 README에 적는다(이 스크립트가 빼고 `excluded`에 남긴다).
process.env.TZ = 'UTC';

import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const require = createRequire(import.meta.url);
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const outDir = path.join(root, 'crates/core/tests/golden/memory');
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

const core = require(path.join(root, 'packages/core/dist/index.js'));
const write = (name, value) => fs.writeFileSync(path.join(outDir, name), JSON.stringify(value, null, 2) + '\n');

// 폴더 아래 전부: 폴더는 `rel/`, 파일은 내용(UTF-8). 경로 순.
function tree(dir) {
  const out = {};
  const walk = (d, prefix) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const rel = prefix ? `${prefix}/${e.name}` : e.name;
      if (e.isDirectory()) {
        out[rel + '/'] = null;
        walk(path.join(d, e.name), rel);
      } else out[rel] = fs.readFileSync(path.join(d, e.name), 'utf8');
    }
  };
  if (fs.existsSync(dir)) walk(dir, '');
  return Object.fromEntries(Object.entries(out).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)));
}

const cp = (a, b) => (a < b ? -1 : a > b ? 1 : 0); // 코드 포인트(UTF-16 단위) 순 — BMP 이름만 쓴다
// localeCompare와 코드 포인트 순이 갈리는 짝이 없어질 때까지 가장 많이 갈리는 이름부터 뺀다.
function dropLocaleInversions(names) {
  const keep = [...new Set(names)];
  const dropped = [];
  for (;;) {
    const count = new Map();
    for (const a of keep)
      for (const b of keep)
        if (a < b && Math.sign(a.localeCompare(b)) !== Math.sign(cp(a, b))) {
          count.set(a, (count.get(a) ?? 0) + 1);
          count.set(b, (count.get(b) ?? 0) + 1);
        }
    if (count.size === 0) return { keep, dropped };
    const [worst] = [...count.entries()].sort((x, y) => y[1] - x[1] || cp(x[0], y[0]))[0];
    dropped.push(worst);
    keep.splice(keep.indexOf(worst), 1);
  }
}

// ── 1. 파일 읽기 ──
const parseCases = [
  '---\nname: a\ndescription: d\nmetadata:\n  type: user\n---\n\nbody\n',
  '﻿---\r\nname: crlf\r\ndescription: 콜론: 포함\r\nmetadata:\r\n  type: feedback\r\n  pinned: true\r\n---\r\n\r\n본문\r\n',
  '---\nname: no-body\ndescription:\nmetadata:\n  type: project\n---',
  '---\nname: a\nmetadata:\n  type: reference\n  pinned: yes\n---\nx',
  '---\nname: a\nmetadata:\n  type: other\n---\nx',
  '---\ndescription: no name\nmetadata:\n  type: user\n---\nx',
  '---\nname: a\n  type: user\n---\nx',
  '---\nname: a\nmetadata:\n  type: user\n----\nx',
  '---\nname: a\nmetadata:\n  type: user\n---trailing\n---\nbody',
  '---\nname:   spaced  \ndescription:\tdesc\t\nmetadata:\n\ttype: user\n---\n  \n  body  \n\n',
  '---\nname: a\nmetadata:\n  type: user\n  pinned: true\nother:\n  pinned: true\n---\n',
  '---\nname: a b\nmetadata:\n  type: user\n---\n',
  '---\nname: ab\nmetadata:\n  type: user\n---\n',
  '---\nname: a\rb\nmetadata:\n  type: user\n---\n',
  '---\nNAME_x: a\nname: real\nmetadata:\n  type: user\n---\n',
  '# 제목\n\n## Summary\n\n요약\n',
  '',
  '---\n\n---\n',
];
write(
  'parse.json',
  parseCases.map((raw) => ({ raw, parsed: core.parseMemoryFile(raw) })),
);

// ── 2. 입력 검사 ──
const G = { scope: 'global', profileId: 'default' };
const P = { scope: 'project', profileId: 'acme-repo-1234abcd' };
const both = [G, P];
const f = (o = {}) => ({ name: 'release-flow', description: '발행할 때 읽는다', type: 'feedback', body: '본문', ...o });
const validateCases = [
  { op: 'add', sides: both, scope: 'global', fields: f() },
  { op: 'add', sides: both, scope: 'project', fields: f({ name: '  x  ', description: '　설명﻿', body: ' 본문\n' }) },
  { op: 'add', sides: both, scope: 'everywhere', fields: f() },
  { op: 'add', sides: [G], scope: 'project', fields: f() },
  { op: 'add', sides: both, scope: 'global', fields: f({ name: undefined }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ name: '   ' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ name: 'ㄱ'.repeat(60) }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ name: 'ㄱ'.repeat(61) }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ name: 'Release' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ name: '../escape' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ name: 'a--b' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ name: 'x\u0085' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ name: '日本語-メモ-٣' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ description: undefined }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ description: '😀'.repeat(75) }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ description: '😀'.repeat(75) + 'a' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ description: '한 줄\n두 줄' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ description: '한 줄\r두 줄' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ description: '한 줄 두 줄' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ type: undefined }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ type: 'User' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ body: undefined }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ body: ' \n\t ' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ body: '가'.repeat(20000) }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ body: '😀'.repeat(10000) + '가' }) },
  { op: 'add', sides: both, scope: 'global', fields: f({ name: 'Bad', description: '', type: 'x', body: '' }) },
  { op: 'update', sides: both, fields: { body: 'x' } },
  { op: 'update', sides: both, target: '  ', fields: { body: 'x' } },
  { op: 'update', sides: both, target: ' t ', fields: {} },
  { op: 'update', sides: both, target: 't', fields: { name: 'Bad' } },
  { op: 'update', sides: both, target: 't', fields: { type: 'nope', body: '' } },
  { op: 'update', sides: both, target: 't', fields: { type: 'user' } },
  { op: 'update', sides: both, target: 't', fields: { name: ' new ', description: ' d ', body: ' b ' } },
  { op: 'delete', sides: both, fields: {} },
  { op: 'delete', sides: both, target: ' gone ', fields: {} },
];
const msg = (fn) => {
  try {
    return { ok: fn() };
  } catch (e) {
    return { error: e.message };
  }
};
write(
  'validate.json',
  validateCases.map((payload) => {
    const r = msg(() => core.parseMemoryWriteRequest(payload));
    if (r.error) return { payload, error: r.error };
    const v = r.ok;
    // 검사를 마친 값(TS는 쓰기 직전에 validate*로 다듬는다).
    if (v.op === 'add') return { payload, ok: { op: 'add', scope: v.scope, ...core.validateMemoryInput(v.fields) } };
    const out = { op: v.op, target: v.target };
    if (v.op === 'update') {
      if (v.fields.name !== undefined) out.name = core.validateMemoryName(v.fields.name);
      if (v.fields.description !== undefined) out.description = core.validateMemoryDescription(v.fields.description);
      if (v.fields.type !== undefined) out.type = core.validateMemoryType(v.fields.type);
      if (v.fields.body !== undefined) out.body = core.validateMemoryBody(v.fields.body);
    }
    return { payload, ok: out };
  }),
);

// ── 3. 쓰기 장면: 기억 30여 개의 파일·목차 바이트 ──
const longBody = '😀'.repeat(4000) + '\n\n' + '긴 본문 '.repeat(1999) + '\n끝'; // 19,999 UTF-16 단위
const candidates = [
  // [자리, 이름, 유형, 설명, 본문]
  ['g', 'role-dev', 'user', '역할: 개발자', '백엔드와 Rust를 쓴다.'],
  ['g', '사용자-역할', 'user', '사용자는 한국어로 대화한다', '본문'],
  ['g', 'a1', 'user', 'a1', 'x'],
  ['g', 'a-1', 'user', 'a-1', 'x'],
  ['g', 'a10', 'user', 'a10', 'x'],
  ['g', 'a2', 'user', 'a2', 'x'],
  ['g', 'commit-style', 'feedback', '커밋 메시지는 한국어 하다체', '사실.\n\n**Why:** 이유.\n\n**How to apply:** 적용.'],
  ['g', '커밋-규칙', 'feedback', '커밋 규칙', '본문'],
  ['g', '검증-먼저', 'feedback', '검증을 먼저 한다', '본문'],
  ['g', 'zeta', 'feedback', '마지막 이름', '본문'],
  ['g', 'alpha-beta', 'feedback', '하이픈', '본문'],
  ['g', 'alpha2', 'feedback', '숫자', '본문'],
  ['g', 'αβγ', 'feedback', '그리스 문자', '본문'],
  ['g', 'émile', 'feedback', '결합 없는 é', '본문'],
  ['g', 'ñandu', 'feedback', 'ñ', '본문'],
  ['g', '123', 'feedback', '숫자만', '본문'],
  ['g', '0-start', 'feedback', '0으로 시작', '본문'],
  ['g', 'x'.repeat(60), 'project', '이름 60자', '본문'],
  ['g', '가'.repeat(60), 'project', '한글 이름 60자', '본문'],
  ['g', 'long-body', 'project', '😀'.repeat(75), longBody],
  ['g', 'spaced-desc', 'project', 'a    b\tc', '본문'],
  ['g', 'dashboard-url', 'reference', 'https://example.com/dash', '본문'],
  ['g', '티켓-위치', 'reference', '티켓', '본문'],
  ['g', '日本語-メモ', 'reference', '일본어 이름', '본문'],
  ['p', 'release-flow', 'project', '발행 순서', '본문'],
  ['p', 'release-flow2', 'project', '발행 순서 2', '본문'],
  ['p', 'release2', 'project', '발행 2', '본문'],
  ['p', '배포-흐름', 'project', '배포', '본문'],
  ['p', 'ref-1', 'reference', 'ref-1', '본문'],
  ['p', 'ref-10', 'reference', 'ref-10', '본문'],
  ['p', 'ref-9', 'reference', 'ref-9', '본문'],
  ['p', 'p-user', 'user', '프로젝트 사용자', '본문'],
  ['p', 'p-feedback', 'feedback', '프로젝트 지침', '본문'],
  ['p', 'only-desc', 'feedback', '설명만 다르다', '본문'],
];
const { keep, dropped } = dropLocaleInversions([
  ...candidates.map((c) => c[1]),
  'zeta-2',
  'renamed-flow',
]);
const kept = candidates.filter((c) => keep.includes(c[1]));
const addOp = ([s, name, type, description, body]) => ({
  op: 'add',
  scope: s === 'g' ? 'global' : 'project',
  fields: { name, description, type, body },
});
const ops = [
  ...kept.filter((c) => c[0] === 'g').slice(0, 1).map(addOp),
  // 직접 넣은 파일: 머리말 없는 .md, 하위 폴더, 유형이 틀린 파일, .md가 아닌 파일은 기억이 아니다.
  { op: 'seed', scope: 'global', file: 'notes.md', content: '# 그냥 메모\n' },
  { op: 'seed', scope: 'global', file: 'sub/inner.md', content: '---\nname: inner\nmetadata:\n  type: user\n---\n\nx\n' },
  { op: 'seed', scope: 'global', file: 'broken.md', content: '---\nname: broken\nmetadata:\n  type: other\n---\n\nx\n' },
  { op: 'seed', scope: 'global', file: 'other.txt', content: '---\nname: txt\nmetadata:\n  type: user\n---\n' },
  ...kept.filter((c) => c[0] === 'g').slice(1).map(addOp),
  ...kept.filter((c) => c[0] === 'p').map(addOp),
  // 거절
  { op: 'add', scope: 'project', fields: { name: 'commit-style', description: 'd', type: 'user', body: 'b' } },
  { op: 'add', scope: 'global', fields: { name: 'release-flow', description: 'd', type: 'user', body: 'b' } },
  { op: 'add', scope: 'global', fields: { name: 'zeta', description: 'd', type: 'user', body: 'b' } },
  { op: 'add', scope: 'global', fields: { name: 'Bad', description: 'd', type: 'user', body: 'b' } },
  { op: 'update', target: 'nope', fields: { body: 'x' } },
  { op: 'update', target: 'zeta', fields: { name: 'commit-style' } },
  { op: 'update', target: 'zeta', fields: {} },
  { op: 'delete', target: 'nope' },
  { op: 'pin', scope: 'global', name: 'nope', pinned: true },
  { op: 'pin', scope: 'global', name: 'release-flow', pinned: true },
  // 고정
  { op: 'pin', scope: 'global', name: 'zeta', pinned: true },
  { op: 'pin', scope: 'global', name: '커밋-규칙', pinned: true },
  { op: 'pin', scope: 'global', name: 'long-body', pinned: true },
  { op: 'pin', scope: 'project', name: '배포-흐름', pinned: true },
  { op: 'pin', scope: 'project', name: 'ref-9', pinned: true },
  { op: 'pin', scope: 'global', name: 'zeta', pinned: true },
  // 고치기
  { op: 'update', target: 'zeta', fields: { name: 'zeta-2' } },
  { op: 'update', target: 'a10', fields: { type: 'reference' } },
  { op: 'update', target: '검증-먼저', fields: { body: '  새 본문\n\n둘째 줄  ' } },
  { op: 'update', target: 'role-dev', fields: { description: '역할:  개발자\t(백엔드)' } },
  { op: 'update', target: 'release-flow', fields: { name: 'renamed-flow', description: '이름을 바꿨다', type: 'feedback', body: '새 본문' } },
  { op: 'update', target: 'ref-9', fields: { body: '고정이 남는다' } },
  // 지우기·풀기
  { op: 'delete', target: 'a2' },
  { op: 'delete', target: 'release2' },
  { op: 'pin', scope: 'global', name: '커밋-규칙', pinned: false },
].filter((o) => {
  const names = [o.fields?.name, o.target, o.name].filter(Boolean);
  return names.every((n) => !dropped.includes(n) || n === 'Bad' || n === 'nope');
});

const sceneRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'ab-golden-memory-'));
const g = core.getGlobalDir(sceneRoot);
const sideOf = (scope) => (scope === 'global' ? G : P);
const indexes = () => ({
  global: fs.existsSync(core.profileIndexPath(g, G.profileId, 'global'))
    ? fs.readFileSync(core.profileIndexPath(g, G.profileId, 'global'), 'utf8')
    : null,
  project: fs.existsSync(core.profileIndexPath(g, P.profileId, 'project'))
    ? fs.readFileSync(core.profileIndexPath(g, P.profileId, 'project'), 'utf8')
    : null,
});
const steps = [];
for (const o of ops) {
  const before = JSON.stringify(tree(g));
  let result;
  try {
    if (o.op === 'seed') {
      const file = path.join(core.profileDocsDir(g, sideOf(o.scope).profileId, o.scope), o.file);
      fs.mkdirSync(path.dirname(file), { recursive: true });
      fs.writeFileSync(file, o.content);
      result = { ok: null };
    } else if (o.op === 'pin') {
      const side = sideOf(o.scope);
      const hit = (await core.readMemories(g, side.profileId, side.scope)).find((r) => r.name === o.name);
      if (!hit) throw new Error(`"${o.name}"에 해당하는 기억이 없다`);
      await core.setDocPinned(g, side.profileId, side.scope, hit.path, o.pinned);
      result = { ok: null };
    } else {
      const payload = { ...o, sides: both };
      result = { ok: await core.applyMemoryWrite(sceneRoot, core.parseMemoryWriteRequest(payload)) };
    }
  } catch (e) {
    result = { error: e.message };
  }
  const unchanged = JSON.stringify(tree(g)) === before;
  if (result.error && !unchanged) throw new Error(`거절인데 파일이 바뀌었다: ${JSON.stringify(o)}`);
  steps.push({ ...o, ...result, indexes: indexes() });
}
// 목차의 각 절 안이 코드 포인트 순인지 확인한다(빼지 못한 이름이 있으면 멈춘다).
for (const s of steps)
  for (const text of Object.values(s.indexes).filter(Boolean)) {
    for (const block of text.split('\n\n#### ')) {
      const names = block
        .split('\n')
        .filter((l) => l.startsWith('- '))
        .map((l) => l.slice(2).split(' — ')[0]);
      const sorted = [...names].sort(cp);
      if (JSON.stringify(names) !== JSON.stringify(sorted)) throw new Error(`코드 포인트 순이 아니다: ${names}`);
    }
  }
write('store-scene.json', {
  now: FIXED,
  sides: { global: G.profileId, project: P.profileId },
  excluded: dropped,
  steps,
  final: tree(g),
});
fs.rmSync(sceneRoot, { recursive: true, force: true });

// ── 4. workspaces.json ──
const wsBase = fs.mkdtempSync(path.join(os.tmpdir(), 'ab-golden-ws-'));
const repo = (name) => {
  const p = path.join(wsBase, 'repos', name);
  fs.mkdirSync(p, { recursive: true });
  return p;
};
const A = repo('a');
const B = repo('b');
const mask = (s) => (s === null ? null : s.split(wsBase).join('<base>'));
const wsScenes = [
  { name: 'first', before: null, record: [A] },
  { name: 'same-again', before: JSON.stringify({ workspaces: [A] }, null, 2) + '\n', record: [A] },
  { name: 'gone-removed', before: JSON.stringify({ workspaces: [path.join(wsBase, 'gone'), A] }, null, 2) + '\n', record: [A] },
  { name: 'two-clones', before: null, record: [A, B] },
  { name: 'broken', before: 'not json', record: [A] },
  { name: 'not-array', before: '{"workspaces": "x"}', record: [A] },
  { name: 'junk-entries', before: JSON.stringify({ workspaces: ['', 5, A] }), record: [A] },
  { name: 'null-json', before: 'null', record: [A] },
  { name: 'compact-same', before: JSON.stringify({ workspaces: [A], extra: 1 }), record: [A] },
];
const wsOut = [];
for (const s of wsScenes) {
  const gdir = core.getGlobalDir(path.join(wsBase, `store-${s.name}`));
  const file = path.join(gdir, 'projects', 'acme', 'workspaces.json');
  if (s.before !== null) {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, s.before);
  }
  for (const r of s.record) await core.recordProjectWorkspace(gdir, 'acme', r);
  wsOut.push({
    name: s.name,
    before: mask(s.before),
    record: s.record.map(mask),
    after: mask(fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : null),
  });
}
write('workspaces.json', { repos: ['repos/a', 'repos/b'], scenes: wsOut });
fs.rmSync(wsBase, { recursive: true, force: true });

// ── 5. 옛 형식 이전 ──
const legacy = (summary, details, tags = '', eol = '\n') =>
  [
    '# 제목',
    '',
    '## Summary',
    '',
    summary,
    '',
    ...(tags ? ['## Tags', '', tags, ''] : []),
    '## Index Entries',
    '',
    '- 배포',
    '',
    '## Details',
    '',
    details,
    '',
  ].join(eol);
const migrateInput = {
  'profiles/default/profile.json': '{"version":1}\n',
  'profiles/default/docs/workflows/git-flow-1x4akpb.md': legacy('main은 릴리스 전용이다.\n태그를 단다.', '본문 첫 줄\n\n## 본문 안 제목\n\n끝', '- pinned'),
  'profiles/default/docs/workflows/release-0aaaaaa.md': legacy('a', '첫째 본문'),
  'profiles/default/docs/conventions/release-1bbbbbb.md': legacy('b', '둘째 본문'),
  'profiles/default/docs/repos/session-capture.md': legacy('세션 캡처', '본문'),
  'profiles/default/docs/role/Notes.md': legacy('역할', '사용자 본문'),
  'profiles/default/docs/domain/notes.md': legacy('도메인', '도메인 본문'),
  'profiles/default/docs/infra/서버-접속-0zzzzzz.md': legacy('서버 접속', 'ssh 주소'),
  'profiles/default/docs/unknown-cat/x-0123456.md': legacy('알 수 없는 분류', '본문'),
  'profiles/default/docs/top-level-0aaaaaa.md': legacy('맨 위', '본문'),
  'profiles/default/docs/already.md': '---\nname: already\ndescription: 이미 새 형식\nmetadata:\n  type: user\n---\n\n본문\n',
  'profiles/default/docs/workflows/already-1aaaaaa.md': legacy('이름 겹침', '본문'),
  'profiles/default/docs/verification/keep.txt': 'md가 아니다\n',
  'profiles/default/docs/workflows/notlegacy.md': '# 머리만 있다\n\n본문\n',
  'profiles/default/docs/conventions/crlf-0cccccc.md': legacy('  줄  바꿈   요약  ', '윈도우\r\n본문', '- other\r\n- pinned', '\r\n'),
  'profiles/default/docs/conventions/late-tags-0dddddd.md': '# t\n\n## Summary   \n\n늦은 태그\n\n## Details\n\n본문\n\n## Tags\n\n- pinned\n',
  'profiles/default/docs/conventions/front-0eeeeee.md': '---\nname: front\nmetadata:\n  type: user\n---\n\n## Summary\n\nx\n',
  'profiles/default/docs/workflows/긴이름-0aaaaaa.md': legacy('긴 이름', '본문').replace('# 제목', '# 긴'),
  ['profiles/default/docs/workflows/' + '가'.repeat(70) + '-0aaaaaa.md']: legacy('아주 긴 이름', '본문'),
  'profiles/default/docs/general/Mixed Case & Symbols!-0fffff1.md': legacy('기호', '본문'),
  'profiles/default/docs/general/!!!.md': legacy('기호만', '본문'),
  'profiles/default/proposals/p.json': '{}\n',
  'profiles/.tmp-x/docs/workflows/skip-0aaaaaa.md': legacy('숨은 자리', '본문'),
  'projects/acme-repo-12345678/workspaces.json': '{\n  "workspaces": []\n}\n',
  'projects/acme-repo-12345678/docs/repos/release-2cccccc.md': legacy('프로젝트 release', '본문'),
  'projects/acme-repo-12345678/docs/repos/local-0dddddd.md': legacy('로컬', '본문'),
  'projects/acme-repo-12345678/docs/workflows/git-flow-0eeeeee.md': legacy('프로젝트 git-flow', '본문'),
  'projects/acme-repo-12345678/docs/workflows/session-capture.md': legacy('겹침 dup', '본문'),
  'projects/other-87654321/docs/domain/local-0ffffff.md': legacy('다른 프로젝트 로컬', '본문'),
  'projects/other-87654321/proposals/x.json': '{}\n',
};
const migRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'ab-golden-migrate-'));
const mg = core.getGlobalDir(migRoot);
for (const [rel, content] of Object.entries(migrateInput)) {
  fs.mkdirSync(path.dirname(path.join(mg, rel)), { recursive: true });
  fs.writeFileSync(path.join(mg, rel), content);
}
const first = await core.migrateLegacyMemory(mg);
const afterFirst = tree(mg);
const second = await core.migrateLegacyMemory(mg);
if (JSON.stringify(tree(mg)) !== JSON.stringify(afterFirst)) throw new Error('두 번째 이전이 파일을 바꿨다');
// 목차 순서 확인(위와 같은 이유).
for (const [rel, text] of Object.entries(afterFirst))
  if (rel.endsWith('index.md') && !rel.startsWith('backups/'))
    for (const block of text.split('\n\n#### ')) {
      const names = block.split('\n').filter((l) => l.startsWith('- ')).map((l) => l.slice(2).split(' — ')[0]);
      if (JSON.stringify(names) !== JSON.stringify([...names].sort(cp))) throw new Error(`코드 포인트 순이 아니다: ${names}`);
    }
write('migrate-scene.json', {
  now: FIXED,
  stamp: path.basename(first.backupDir).replace(/^migrate-/, ''),
  input: migrateInput,
  first: { migrated: first.migrated, backupDir: path.relative(mg, first.backupDir) },
  second: { migrated: second.migrated, backupDir: second.backupDir },
  after: afterFirst,
});
fs.rmSync(migRoot, { recursive: true, force: true });

console.log(`golden/memory: 이름 ${kept.length}개(뺀 이름 ${dropped.join(', ') || '없음'}), 단계 ${steps.length}개`);
