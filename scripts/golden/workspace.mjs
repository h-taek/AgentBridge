// 정답(golden) 생성: 저장소와 신원(작업 2-1). 지금 TS 구현(packages/core dist, apps/extension attachmentStore)이 낸 값을
// crates/core/tests/golden/workspace/ 에 쓴다. 먼저 `pnpm install --offline --frozen-lockfile && pnpm -r build`.
// pnpm을 못 쓰면 `AB_TS_ROOT=<이미 빌드된 폴더> node scripts/golden/workspace.mjs`.
//
//   node scripts/golden/workspace.mjs
//
// 시각은 `Date`를 고정 시각을 돌려주는 하위 클래스로 바꿔 `Date.now()`와 `new Date()`를 함께 고정한다.
// 가린 칸은 golden/workspace/README.md에 적는다.
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import vm from 'node:vm';

const require = createRequire(import.meta.url);
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
// TS 구현(빌드된 packages/core dist, apps/extension 소스)을 읽는 폴더. pnpm을 못 쓰는 환경에서는 이미 빌드된 메인 폴더를 준다.
const tsRoot = process.env.AB_TS_ROOT || root;
const outDir = path.join(root, 'crates/core/tests/golden/workspace');
fs.mkdirSync(outDir, { recursive: true });

// ── 시각 고정 ──
const RealDate = Date;
let fixedMs = RealDate.parse('2026-01-01T00:00:00.000Z');
globalThis.Date = class extends RealDate {
  constructor(...a) {
    if (a.length === 0) super(fixedMs);
    else super(...a);
  }
  static now() {
    return fixedMs;
  }
};
const setNow = (iso) => {
  fixedMs = RealDate.parse(iso);
};

const core = require(path.join(tsRoot, 'packages/core/dist/index.js'));
const write = (name, value) =>
  fs.writeFileSync(path.join(outDir, name), JSON.stringify(value, null, 2) + '\n');
const wf = (s) => s.toWellFormed(); // 반쪽 서리게이트는 파일 이름으로 쓸 때와 같이 U+FFFD가 된다.

// ── 1. 워크스페이스 id ──
const idPaths = [
  '/golden/project',
  '/golden/My Project',
  '/golden/한글 폴더',
  '/golden/' + '한글'.normalize('NFD'),
  '/golden/😀 emoji',
  '/golden/' + '😀'.repeat(40),
  '/golden/' + 'a'.repeat(63) + '😀',
  '/golden/' + 'a'.repeat(64) + 'b',
  '/golden/' + 'x'.repeat(100),
  '/golden/' + 'ㄱ'.repeat(70),
  '/golden/.hidden',
  '/golden/..dots',
  '/golden/---dash',
  '/golden/trail--',
  '/golden/a-b_c.d',
  '/golden/tab\tname',
  '/golden/nb sp',
  '/golden/ideo　space',
  '/golden/two  spaces',
  '/golden/bom﻿name',
  '/golden/nel\u0085name',
  '/golden/ls name',
  '/golden/back\\slash',
  '/golden/ctl\u0001name',
  '/golden/del\u007fname',
  '/golden/écombining',
  '/golden/é-precomposed',
  '/golden/' + 'é'.repeat(40),
  '/golden/...',
  '/golden/-',
  '/golden/workspace',
  '/golden/Workspace',
  '/golden/dir/',
  '/golden/a/../b',
  '/golden/a/./b',
  '/golden//double',
  '/',
  '/golden/日本語プロジェクト',
  '/golden/עברית',
  '/golden/emoji👨‍👩‍👧family',
  '/golden/space at end ',
  '/golden/ leading space',
  '/golden/under_score',
  '/golden/UPPER',
  '/golden/dot.in.name',
  '/golden/한' + '각'.repeat(5),
];
write(
  'ids.json',
  idPaths.map((p) => ({
    path: p,
    id: wf(core.deterministicWorkspaceId(p)),
    digest: core.workspacePathDigest(p),
  })),
);

// ── 2. 프로젝트 키 ──
const remotes = [
  'git@github.com:h-taek/AgentBridge.git',
  'https://github.com/h-taek/AgentBridge',
  'https://github.com/h-taek/AgentBridge.git/',
  'ssh://git@github.com:22/h-taek/Agent.git',
  'ssh://git@github.com/h-taek/Agent.git',
  'GIT@GitHub.com:Org/Repo.GIT',
  'https://user:pw@host.example.com:8443/a/b/c.git',
  'git://example.org/x.git',
  'file:///srv/repos/proj.git',
  '/srv/repos/local.git',
  '  https://github.com/a/b  ',
  '',
  'https://github.com//a///b',
  'host:path/to/repo',
  'https://gitlab.com/group/sub/project.git',
  'https://github.com/한글/저장소.git',
  'https://github.com/a/very-long-' + 'n'.repeat(80) + '.git',
  'https://github.com/.hidden/-weird-.git',
  'https://github.com/o/한글',
  'https://github.com/o/저장소.git',
  'git@github.com:o/한.GIT',
  'https://github.com/o/é',
];
write('remotes.json', {
  remotes: remotes.map((raw) => {
    const normalized = core.normalizeRemoteUrl(raw);
    return { raw, normalized, profileId: normalized ? core.profileIdForRemote(normalized) : null };
  }),
  paths: ['/golden/project', '/golden/My Project', '/golden/한글 폴더', '/golden/' + 'z'.repeat(80), '/golden/..', '/'].map(
    (p) => ({ path: p, profileId: core.profileIdForPath(p) }),
  ),
});

// ── 3. 막힌 폴더 ──
const home = '/Users/golden';
const guardPaths = [
  '/Users/golden',
  // '/Users/golden/'(홈 끝에 슬래시)는 TS가 막지 못한다. Rust는 막는다(README).
  '/Users/golden/.codex',
  '/Users/golden/.codex/x/y',
  '/Users/golden/.agents',
  '/Users/golden/.gemini/a',
  '/Users/golden/.claude',
  '/Users/golden/.claude/projects',
  '/Users/golden/.antigravity',
  '/Users/golden/.antigravity-ide/z',
  '/Users/golden/.antigravitycli',
  '/Users/golden/.codexish',
  '/Users/golden/proj',
  '/Users/golden/proj/.codex',
  '/Users/goldenx/.codex',
  '/elsewhere/.codex',
  '/Users',
  '/Users/golden/./.codex',
  '/Users/golden/a/../.claude',
];
write(
  'guard.json',
  guardPaths.map((p) => ({ path: p, home, blocked: core.findBlockedGlobalCliConfigDir(p, home) })),
);

// ── 4. 첨부 이름 ── (apps/extension/src/core/attachmentStore.ts를 그대로 옮겨 돌린다)
{
  const ts = require(path.join(tsRoot, 'apps/extension/node_modules/typescript'));
  const src = fs.readFileSync(path.join(tsRoot, 'apps/extension/src/core/attachmentStore.ts'), 'utf8');
  const js = ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: 'ES2022' } }).outputText;
  const mod = { exports: {} };
  const fakeRequire = (id) => {
    if (id === '@agentbridge/core') return core;
    if (id === './workspaceStore') return { getStorageRootPath: () => '/golden-root' };
    return require(id);
  };
  vm.runInNewContext(js, { module: mod, exports: mod.exports, require: fakeRequire, console, process, Buffer }, {});
  const att = mod.exports;
  const names = [
    'screenshot.png',
    'a/b/screenshot.png',
    '../../etc/passwd',
    '.gitignore',
    '',
    '  --a  b--.txt',
    'a\u0001b\u007fc.PNG',
    'x.averyveryverylongextension',
    '한글 이름.png',
    'name.',
    '...',
    'a.b.c.tar.gz',
    '😀'.repeat(50) + '.png',
    'b'.repeat(120) + '.txt',
    'tab\tin name.md',
    'nb sp.txt',
    '　lead.txt',
    'dir/',
    '.hidden.txt',
    'a. ',
    '-.png',
    ' .png',
    'x.😀😀😀😀😀😀😀😀😀😀',
  ];
  write('attachments.json', {
    names: names.map((raw) => ({ raw, name: wf(att.sanitizeAttachmentName(raw)) })),
    files: [
      ['/golden/project', 'screenshot.png'],
      ['/golden/한글 폴더', '한글 이름.png'],
      ['/golden/My Project', '../x.txt'],
    ].map(([workspacePath, filename]) => ({
      workspacePath,
      filename,
      file: path.basename(att.attachmentPathFor(workspacePath, filename)),
    })),
  });
}

// ── 5. workspace.json 바이트 ──
const U1 = '11111111-1111-4111-8111-111111111111';
const U2 = '22222222-2222-4222-8222-222222222222';
const U3 = '33333333-3333-4333-8333-333333333333';
const U4 = '44444444-4444-4444-8444-444444444444';

// 5a. 순서대로 실행하는 장면. 줄마다 그 뒤 workspace.json 글자 그대로를 적는다.
const ops = [
  { at: '2026-01-02T03:04:05.006Z', op: 'create', folder: '/golden/한글 project' },
  { at: '2026-01-02T03:05:00.000Z', op: 'addSession', sessionId: U1, model: 'claude', kind: 'cli' },
  { at: '2026-01-02T03:06:00.000Z', op: 'addSession', sessionId: U2, model: 'codex', kind: 'cli', init: { title: '서브 😀', parentSessionId: U1, agentName: 'sub-1', subModel: 'gpt-x', subEffort: 'high' } },
  { at: '2026-01-02T03:06:30.000Z', op: 'addSession', sessionId: U2, model: 'codex', kind: 'cli' },
  { at: '2026-01-02T03:07:00.000Z', op: 'addSession', sessionId: U3, model: 'agy', kind: 'shell' },
  { at: '2026-01-02T03:08:00.000Z', op: 'updateSession', sessionId: U1, patch: { modelSessionId: 'abc-123', lastChattedAt: '2026-01-02T03:08:00.000Z' } },
  { at: '2026-01-02T03:09:00.000Z', op: 'updateSession', sessionId: U1, patch: { title: '메인 "따옴표"\n줄바꿈', lastOpenedAt: '2026-01-02T03:09:00.000Z' } },
  { at: '2026-01-02T03:10:00.000Z', op: 'updateSession', sessionId: U1, patch: { title: null } },
  { at: '2026-01-02T03:11:00.000Z', op: 'updateSession', sessionId: U2, patch: { closedAt: '2026-01-02T03:11:00.000Z', cleanedAt: '2026-01-02T03:11:00.000Z' } },
  { at: '2026-01-02T03:12:00.000Z', op: 'updateSession', sessionId: U2, patch: { closedAt: null } },
  { at: '2026-01-02T03:13:00.000Z', op: 'updateSession', sessionId: U3, patch: { boardHiddenAt: '2026-01-02T03:13:00.000Z' } },
  { at: '2026-01-02T03:14:00.000Z', op: 'updateSession', sessionId: U3, patch: { boardHiddenAt: null } },
  { at: '2026-01-02T03:15:00.000Z', op: 'updateMeta', patch: { title: '새 제목' } },
  { at: '2026-01-02T03:16:00.000Z', op: 'updateMeta', patch: { folderMark: { dev: '16777234', ino: '9007199254740993', birthtimeNs: '1767236645006123456' } } },
  { at: '2026-01-02T03:17:00.000Z', op: 'deleteSession', sessionId: U1 },
  { at: '2026-01-02T03:18:00.000Z', op: 'deleteSession', sessionId: U4 },
  { at: '2026-01-02T03:19:00.000Z', op: 'deleteSession', sessionId: U3 },
];
async function runScene() {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'ab-golden-'));
  try {
    const store = core.createWorkspaceStore({ rootPathForTesting: tmp });
    const steps = [];
    let ws = null;
    const wsFile = () => fs.readFileSync(path.join(tmp, 'workspaces', ws, 'workspace.json'), 'utf8');
    for (const o of ops) {
      setNow(o.at);
      if (o.op === 'create') ws = store.getOrCreateWorkspaceId(o.folder);
      else if (o.op === 'addSession') await store.addSession(ws, o.model, o.kind, o.sessionId, o.init);
      else if (o.op === 'updateSession') {
        const patch = {};
        for (const [k, v] of Object.entries(o.patch)) patch[k] = v === null && !['modelSessionId', 'closedAt'].includes(k) ? undefined : v;
        await store.updateSessionMeta(ws, o.sessionId, patch);
      } else if (o.op === 'updateMeta') await store.updateWorkspaceMeta(ws, o.patch);
      else if (o.op === 'deleteSession') await store.deleteSession(ws, o.sessionId);
      steps.push({ ...o, workspaceId: ws, json: wsFile() });
    }
    return steps;
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}
write('store-scene.json', await runScene());

// 5b. 실제 파일을 읽고 고쳐 쓴 바이트(모르는 칸·칸 순서 보존, 옛 형식 흡수).
const rwInputs = {
  'full-with-unknown-keys': JSON.stringify(
    {
      workspaceId: 'proj-ab12',
      title: '프로젝트 😀',
      createdAt: '2025-12-01T00:00:00.000Z',
      updatedAt: '2025-12-02T00:00:00.000Z',
      workspacePath: '/golden/proj',
      sessions: [
        { sessionId: U1, model: 'claude', modelSessionId: 'abc', createdAt: '2025-12-01T00:00:00.000Z', closedAt: null, kind: 'cli', title: 'a b\u0001', futureField: { nested: [1, 2.5, null, true] } },
        { sessionId: U2, model: 'codex', modelSessionId: null, createdAt: '2025-12-01T00:00:01.000Z', closedAt: '2025-12-01T01:00:00.000Z', parentSessionId: U1, agentName: 'sub', subModel: 'm', subEffort: 'low', lastChattedAt: '2025-12-01T00:30:00.000Z', cleanedAt: '2025-12-01T02:00:00.000Z', mergedAt: 'x', roundKeptAt: 'y', boardHiddenAt: 'z', lastOpenedAt: 'q' },
      ],
      primarySessionId: U1,
      compactionInProgress: { pid: 4242, startedAt: 1767225600000 },
      codexHookTrust: 'trusted',
      folderMark: { dev: '16777234', ino: '12345678901234567', birthtimeNs: '1700000000123456789' },
      futureTop: { a: [] , b: {} },
    },
    null,
    2,
  ),
  'minimal-missing-defaults': JSON.stringify(
    { workspaceId: 'min-0001', title: 't', createdAt: '2025-01-01T00:00:00.000Z', updatedAt: '2025-01-01T00:00:00.000Z', workspacePath: '/golden/min' },
    null,
    2,
  ),
  'null-primary-and-trailing-newline': JSON.stringify(
    { workspaceId: 'nl-0001', title: 't', createdAt: 'c', updatedAt: 'u', workspacePath: '/p', sessions: [], primarySessionId: null, compactionInProgress: null },
    null,
    2,
  ) + '\n',
};
const legacySessions = JSON.stringify([
  { sessionId: U1, model: 'claude', name: '옛 세션', createdAt: '2025-06-01T00:00:00.000Z', lastActiveAt: '2025-06-02T00:00:00.000Z', active: true, modelSessionId: 'old-1' },
  { sessionId: U2, model: 'codex', createdAt: '2025-06-01T01:00:00.000Z', active: false },
  { sessionId: 'not-a-uuid', model: 'claude' },
  { sessionId: U3 },
  'junk',
]);
const rwCases = [];
for (const [name, input] of Object.entries(rwInputs)) {
  for (const [opName, run] of [
    ['updateMeta-title', (store, id) => store.updateWorkspaceMeta(id, { title: '바뀐 제목' })],
    ['updateMeta-folderMark', (store, id) => store.updateWorkspaceMeta(id, { folderMark: { dev: '1', ino: '2', birthtimeNs: '3' } })],
    ['updateSession', (store, id) => store.updateSessionMeta(id, U1, { lastChattedAt: '2026-01-05T00:00:00.000Z', title: undefined })],
  ]) {
    const id = JSON.parse(input).workspaceId;
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'ab-golden-'));
    try {
      const store = core.createWorkspaceStore({ rootPathForTesting: tmp });
      fs.mkdirSync(path.join(tmp, 'workspaces', id), { recursive: true });
      fs.writeFileSync(path.join(tmp, 'workspaces', id, 'workspace.json'), input);
      setNow('2026-01-06T00:00:00.000Z');
      let error = null;
      try {
        await run(store, id);
      } catch (e) {
        error = String(e.message);
      }
      rwCases.push({
        name: `${name}/${opName}`,
        workspaceId: id,
        input,
        op: opName,
        error,
        output: fs.readFileSync(path.join(tmp, 'workspaces', id, 'workspace.json'), 'utf8'),
      });
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  }
}
// 옛 형식 흡수
for (const [name, input, withLegacy] of [
  ['legacy-empty-object', '{}', true],
  ['legacy-empty-no-sessions-file', '{}', false],
  ['legacy-with-title-path', JSON.stringify({ title: '제목', workspacePath: '/golden/legacy', codexHookTrust: 'pending', folderMark: { dev: '1', ino: '2', birthtimeNs: '3' } }), true],
]) {
  const id = 'legacy-0001';
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'ab-golden-'));
  try {
    const store = core.createWorkspaceStore({ rootPathForTesting: tmp });
    fs.mkdirSync(path.join(tmp, 'workspaces', id), { recursive: true });
    fs.writeFileSync(path.join(tmp, 'workspaces', id, 'workspace.json'), input);
    if (withLegacy) fs.writeFileSync(path.join(tmp, 'workspaces', id, 'sessions.json'), legacySessions);
    setNow('2026-01-06T00:00:00.000Z');
    await store.loadWorkspace(id);
    rwCases.push({
      name,
      workspaceId: id,
      input,
      legacySessions: withLegacy ? legacySessions : null,
      op: 'load',
      error: null,
      output: fs.readFileSync(path.join(tmp, 'workspaces', id, 'workspace.json'), 'utf8'),
    });
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}
write('rw-cases.json', rwCases);

// 5c. 다이제스트 충돌: 같은 id에 다른 폴더를 기록해 두고 getOrCreateWorkspaceId가 거절하는지.
{
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'ab-golden-'));
  try {
    const store = core.createWorkspaceStore({ rootPathForTesting: tmp });
    const id = core.deterministicWorkspaceId('/golden/clash');
    fs.mkdirSync(path.join(tmp, 'workspaces', id), { recursive: true });
    fs.writeFileSync(path.join(tmp, 'workspaces', id, 'workspace.json'), JSON.stringify({ workspaceId: id, workspacePath: '/golden/other' }));
    let refused = false;
    try {
      store.getOrCreateWorkspaceId('/golden/clash');
    } catch {
      refused = true;
    }
    write('collision.json', { folder: '/golden/clash', recordedPath: '/golden/other', refused });
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

// ── 6. 이어받기 ──
// 실행마다 새 임시 폴더(`/tmp` 실경로 아래)에서 돈다. id·프로젝트 기억 키는 경로로 정해져 실행마다 달라지므로 결과 글자에서
// `<id:옛>` 같은 자리표시로 바꾼다(`<base>`는 장면 폴더). Rust 시험도 같은 규칙으로 바꾼 뒤 비교한다.
const takeoverBase = fs.mkdtempSync(path.join(fs.realpathSync('/tmp'), 'ab-golden-takeover-'));
const maskMarks = (s) => s.replace(/"(dev|ino|birthtimeNs)": "\d+"/g, '"$1": "<$1>"');
function listTree(dir) {
  const out = [];
  const walk = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const rel = path.relative(dir, path.join(d, e.name));
      if (e.isDirectory()) {
        out.push(rel + '/');
        walk(path.join(d, e.name));
      } else out.push(rel);
    }
  };
  walk(dir);
  return out;
}
async function takeoverScene(name, setup) {
  const base = path.join(takeoverBase, name);
  fs.mkdirSync(path.join(base, 'projects'), { recursive: true });
  fs.mkdirSync(path.join(base, 'store'), { recursive: true });
  const store = core.createWorkspaceStore({ rootPathForTesting: path.join(base, 'store') });
  setNow('2026-02-01T00:00:00.000Z');
  const calls = [];
  const deps = {
    listWorkspaces: () => store.listWorkspaces(),
    readFolderMark: core.readFolderMark,
    repairWorktrees: async (repo, trees) => {
      calls.push({ repo: path.relative(base, repo), trees: trees.map((t) => path.relative(base, t)) });
    },
    resolveProjectProfileId: (cwd) => core.resolveProjectProfileKey(cwd, {}),
    log: () => {},
  };
  const ctx = { base, store, calls, deps, storeRoot: path.join(base, 'store'), labels: {} };
  const target = await setup(ctx);
  setNow('2026-02-02T00:00:00.000Z');
  const result = await core.takeOverRenamedWorkspace(ctx.storeRoot, target, deps);
  const wsDir = path.join(ctx.storeRoot, 'workspaces');
  const jsons = {};
  for (const id of fs.existsSync(wsDir) ? fs.readdirSync(wsDir) : []) {
    const p = path.join(wsDir, id, 'workspace.json');
    if (fs.existsSync(p)) jsons[id] = maskMarks(fs.readFileSync(p, 'utf8'));
  }
  let text = JSON.stringify({
    result,
    calls,
    workspaceJsons: jsons,
    tree: listTree(ctx.storeRoot),
    projects: listTree(path.join(base, 'projects')),
  });
  text = text.split(base).join('<base>');
  // 기억 키(`<이름>-<8자>`)가 id(`<이름>-<4자>`)를 앞에 품으므로 키를 먼저 바꾼다.
  for (const [label, dir] of Object.entries(ctx.labels)) text = text.split(core.profileIdForPath(dir)).join(`<key:${label}>`);
  for (const [label, dir] of Object.entries(ctx.labels)) text = text.split(core.deterministicWorkspaceId(dir)).join(`<id:${label}>`);
  const out = JSON.parse(text);
  out.workspaceJsons = Object.fromEntries(Object.entries(out.workspaceJsons).sort(([a], [b]) => (a < b ? -1 : 1)));
  out.tree.sort();
  out.projects.sort();
  if (out.result.candidates) out.result.candidates.sort();
  fs.rmSync(base, { recursive: true, force: true });
  return { name, ...out };
}
const seed = async ({ store, storeRoot, labels }, oldDir, label = 'old') => {
  fs.mkdirSync(oldDir, { recursive: true });
  labels[label] = oldDir;
  const id = store.getOrCreateWorkspaceId(oldDir);
  await core.syncFolderMark(store, id, oldDir);
  await store.addSession(id, 'claude', 'cli', U1);
  fs.writeFileSync(path.join(storeRoot, 'workspaces', id, 'turns.jsonl'), '{"id":"t1"}\n{"id":"한글"}\n');
  fs.writeFileSync(path.join(storeRoot, 'workspaces', id, 'sessions', U1, 'replay.log'), 'abc');
  const key = core.profileIdForPath(oldDir);
  fs.mkdirSync(path.join(storeRoot, 'global', 'projects', key), { recursive: true });
  fs.writeFileSync(path.join(storeRoot, 'global', 'projects', key, 'index.md'), '# 기억\n');
  return id;
};
const scenes = [];
scenes.push(
  await takeoverScene('rename', async (c) => {
    const oldDir = path.join(c.base, 'projects', 'old name');
    const id = await seed(c, oldDir);
    const newDir = path.join(c.base, 'projects', '새 이름');
    fs.renameSync(oldDir, newDir);
    c.labels.new = newDir;
    // trees가 있으면 worktree 복구를 부른다.
    fs.mkdirSync(path.join(c.storeRoot, 'workspaces', id, 'trees', 'sub-1'), { recursive: true });
    fs.mkdirSync(path.join(c.storeRoot, 'workspaces', id, 'trees', '.hidden'), { recursive: true });
    return core.canonicalWorkspacePath(newDir);
  }),
);
scenes.push(
  await takeoverScene('move', async (c) => {
    const oldDir = path.join(c.base, 'projects', 'proj');
    await seed(c, oldDir);
    fs.mkdirSync(path.join(c.base, 'projects', 'deeper'), { recursive: true });
    const newDir = path.join(c.base, 'projects', 'deeper', 'proj');
    fs.renameSync(oldDir, newDir);
    c.labels.new = newDir;
    return core.canonicalWorkspacePath(newDir);
  }),
);
scenes.push(
  await takeoverScene('unreadable-mark', async (c) => {
    await seed(c, path.join(c.base, 'projects', 'proj'));
    return core.canonicalWorkspacePath(path.join(c.base, 'projects', 'does-not-exist'));
  }),
);
scenes.push(
  await takeoverScene('same-path', async (c) => {
    const oldDir = path.join(c.base, 'projects', 'proj');
    await seed(c, oldDir);
    return core.canonicalWorkspacePath(oldDir);
  }),
);
scenes.push(
  await takeoverScene('two-candidates', async (c) => {
    const oldDir = path.join(c.base, 'projects', 'proj');
    const id = await seed(c, oldDir);
    // 같은 표지를 가진 기록을 하나 더 만든다(손으로 복사한 경우).
    const copyId = 'copy-0000';
    fs.cpSync(path.join(c.storeRoot, 'workspaces', id), path.join(c.storeRoot, 'workspaces', copyId), { recursive: true });
    const m = JSON.parse(fs.readFileSync(path.join(c.storeRoot, 'workspaces', copyId, 'workspace.json'), 'utf8'));
    m.workspaceId = copyId;
    m.workspacePath = path.join(c.base, 'projects', 'proj-copy');
    fs.writeFileSync(path.join(c.storeRoot, 'workspaces', copyId, 'workspace.json'), JSON.stringify(m, null, 2));
    const newDir = path.join(c.base, 'projects', 'renamed');
    fs.renameSync(oldDir, newDir);
    c.labels.new = newDir;
    return core.canonicalWorkspacePath(newDir);
  }),
);
scenes.push(
  await takeoverScene('resume-interrupted', async (c) => {
    const oldDir = path.join(c.base, 'projects', 'proj');
    const id = await seed(c, oldDir);
    const newDir = path.join(c.base, 'projects', 'renamed');
    fs.renameSync(oldDir, newDir);
    c.labels.new = newDir;
    const newId = core.deterministicWorkspaceId(newDir);
    // 1단계(폴더 이동)만 끝난 상태.
    fs.renameSync(path.join(c.storeRoot, 'workspaces', id), path.join(c.storeRoot, 'workspaces', newId));
    return core.canonicalWorkspacePath(newDir);
  }),
);
scenes.push(
  await takeoverScene('other-project-same-name', async (c) => {
    const oldDir = path.join(c.base, 'projects', 'proj');
    const id = await seed(c, oldDir);
    // 같은 id 자리에 다른 폴더(다른 표지)가 기록돼 있다.
    const other = path.join(c.base, 'other', 'proj');
    fs.mkdirSync(other, { recursive: true });
    c.labels.other = other;
    const m = JSON.parse(fs.readFileSync(path.join(c.storeRoot, 'workspaces', id, 'workspace.json'), 'utf8'));
    const otherId = core.deterministicWorkspaceId(other);
    fs.renameSync(path.join(c.storeRoot, 'workspaces', id), path.join(c.storeRoot, 'workspaces', otherId));
    m.workspaceId = otherId;
    fs.writeFileSync(path.join(c.storeRoot, 'workspaces', otherId, 'workspace.json'), JSON.stringify(m, null, 2));
    return core.canonicalWorkspacePath(other);
  }),
);
scenes.push(
  await takeoverScene('new-project-key-exists', async (c) => {
    const oldDir = path.join(c.base, 'projects', 'proj');
    await seed(c, oldDir);
    const newDir = path.join(c.base, 'projects', 'renamed');
    fs.renameSync(oldDir, newDir);
    c.labels.new = newDir;
    const newKey = core.profileIdForPath(newDir);
    fs.mkdirSync(path.join(c.storeRoot, 'global', 'projects', newKey), { recursive: true });
    fs.writeFileSync(path.join(c.storeRoot, 'global', 'projects', newKey, 'index.md'), '새 것');
    return core.canonicalWorkspacePath(newDir);
  }),
);
write('takeover.json', { scenes });
fs.rmSync(takeoverBase, { recursive: true, force: true });
console.log('golden/workspace 생성 완료:', outDir);
