// 브랜치 옮기기 막기: 도는 세션 · 충돌 처리 중 · 커밋하지 않은 변경. core 연결·git 백엔드는 가짜다.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { SessionListItem } from '@agentbridge/ui/protocol';
import { AppError } from '../../invoke';
import type { GitStatus } from './api';

let list: SessionListItem[] = [];
const gitStatus = vi.fn<(cwd: string) => Promise<GitStatus>>();
const gitToplevel = vi.fn<(cwd: string) => Promise<string>>();
vi.mock('./api', () => ({ gitStatus: (cwd: string) => gitStatus(cwd), gitToplevel: (cwd: string) => gitToplevel(cwd) }));
vi.mock('../../core/client', () => ({
  conn: () => ({ epoch: 1, state: 'ready' }),
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
  request: async (m: string) => (m === 'session.list' ? list : null),
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
}));
vi.mock('../../app_store/api', () => ({
  readAppSettings: async () => ({}),
  readWindowState: async () => null,
  writeWindowState: async () => {},
}));
vi.mock('../../overlays', () => ({ toast: async () => null, openMenu: async () => null, openPopover: () => () => {}, confirm: async () => null }));

const flush = () => new Promise((r) => setTimeout(r, 0));
const session = (id: string, over: Partial<SessionListItem> = {}): SessionListItem => ({
  sessionId: id,
  model: 'claude',
  modelSessionId: null,
  createdAt: '2026-12-01T00:00:00Z',
  closedAt: null,
  running: true,
  activity: 'idle',
  cwd: '/ws',
  viewers: 0,
  title: id,
  ...over,
});
const status = (over: Partial<GitStatus> = {}): GitStatus => ({
  root: '/ws',
  prefix: '',
  branch: { head: 'main', oid: 'abc', upstream: null, ahead: 0, behind: 0 },
  staged: [],
  changes: [],
  operation: null,
  conflicts: 0,
  ignored: [],
  ...over,
});
const change = { path: 'a.txt', status: 'M' as const };

async function setup(sessions: SessionListItem[]) {
  vi.resetModules();
  list = sessions;
  const store = await import('../../state/store');
  store.openWorkspace('/ws');
  await flush();
  await store.refreshSessions('/ws');
  await flush();
  return (await import('./guard')).canSwitchBranch;
}

// 폴더 → 작업 트리 맨 위(git rev-parse --show-toplevel). 없으면 폴더 자신이다. 그 밖의 값은 시험이 정한다.
const tops: Record<string, string> = {};
const topsOf = (over: Partial<GitStatus> = {}) => async (cwd: string) => status({ ...over, root: tops[cwd] ?? cwd });

beforeEach(() => {
  gitStatus.mockReset();
  gitToplevel.mockReset();
  gitToplevel.mockImplementation(async (cwd) => tops[cwd] ?? cwd);
  for (const k of Object.keys(tops)) delete tops[k];
});

describe('canSwitchBranch', () => {
  it('allows switching when nothing runs, nothing is changed and no conflict is pending', async () => {
    gitStatus.mockResolvedValue(status());
    const can = await setup([session('s1', { running: false })]);
    expect(await can('/ws')).toEqual({ ok: true });
  });

  // 잡는 결함: 도는 세션이 있는데 옮기면 그 세션의 작업 폴더가 발밑에서 바뀐다.
  it('blocks while a harness session runs in the folder and names it', async () => {
    gitStatus.mockResolvedValue(status());
    const can = await setup([session('s1', { title: 'refactor pty' })]);
    const r = await can('/ws');
    expect(r.ok).toBe(false);
    expect(r.ok === false && r.reason).toContain('refactor pty');
  });

  // 잡는 결함: 터미널 세션이나 격리 서브(자기 worktree)가 메인 폴더의 옮기기를 막으면 늘 막혀 쓸 수 없다.
  it('ignores terminal sessions and isolated sub sessions living in their own worktree', async () => {
    gitStatus.mockImplementation(topsOf());
    const can = await setup([
      session('sh', { model: null, kind: 'shell' }),
      session('sub', { cwd: '/trees/sub' }),
    ]);
    expect(await can('/ws')).toEqual({ ok: true });
    // 반대로 그 worktree를 옮기려 하면 그 서브가 막는다.
    const r = await can('/ws', '/trees/sub');
    expect(r.ok).toBe(false);
  });

  it('blocks on uncommitted changes, staged or not, untracked included', async () => {
    const can = await setup([]);
    for (const s of [status({ staged: [change] }), status({ changes: [change] }), status({ changes: [{ path: 'n', status: 'U' }] })]) {
      gitStatus.mockResolvedValue(s);
      const r = await can('/ws');
      expect(r.ok).toBe(false);
    }
  });

  // 잡는 결함: 충돌 처리 중(rebase 등)에는 변경 목록이 비어 보이는 순간이 있어도 옮기면 작업이 깨진다.
  it('blocks during an operation or with conflict files, and says conflict before changes', async () => {
    const can = await setup([]);
    gitStatus.mockResolvedValue(status({ operation: 'rebase' }));
    const a = await can('/ws');
    gitStatus.mockResolvedValue(status({ conflicts: 1, changes: [{ path: 'a', status: '!' }] }));
    const b = await can('/ws');
    gitStatus.mockResolvedValue(status({ changes: [change] }));
    const c = await can('/ws');
    expect(a.ok === false && a.reason).toBeTruthy();
    expect(b.ok === false && b.reason).toBe(a.ok === false ? a.reason : '');
    expect(c.ok === false && c.reason).not.toBe(a.ok === false ? a.reason : '');
  });

  it('refuses with the git error when the folder cannot be read as a repository', async () => {
    const can = await setup([]);
    gitStatus.mockImplementation(async () => {
      throw new Error('Git 저장소가 아니다');
    });
    expect(await can('/ws')).toEqual({ ok: false, reason: 'Git 저장소가 아니다' });
  });

  // 잡는 결함: 글자만 비교해, 같은 작업 트리의 하위 폴더를 워크스페이스로 연 세션(cwd가 /repo/pkg)이나 링크 경로로 닿는 세션을
  // 놓쳐 도는 세션 발밑에서 브랜치가 바뀐다. 다른 워크스페이스에서 도는 세션도 센다.
  it('blocks for a session in a subfolder or behind a link of the same working tree, even from another workspace', async () => {
    tops['/ws'] = '/repo';
    tops['/repo/pkg'] = '/repo';
    tops['/link/to/repo'] = '/repo';
    gitStatus.mockImplementation(topsOf());
    const can = await setup([]);
    const store = await import('../../state/store');
    store.openWorkspace('/repo/pkg');
    await flush();
    for (const cwd of ['/repo/pkg', '/link/to/repo']) {
      list = [session('deep', { cwd, title: 'deep one' })];
      await store.refreshSessions('/repo/pkg');
      await flush();
      const r = await can('/ws');
      expect(r.ok, cwd).toBe(false);
      expect(r.ok === false && r.reason).toContain('deep one');
    }
  });

  // 잡는 결함: 하위 폴더도 막으려다 격리 서브의 worktree(/repo/trees/x — 맨 위가 따로)까지 메인 옮기기를 막아 늘 막힌다.
  it('does not count a session in a nested linked worktree that has its own top', async () => {
    tops['/ws'] = '/repo';
    tops['/repo/trees/x'] = '/repo/trees/x';
    gitStatus.mockImplementation(topsOf());
    const can = await setup([session('sub', { cwd: '/repo/trees/x' })]);
    expect(await can('/ws')).toEqual({ ok: true });
  });

  // 잡는 결함: 세션 폴더의 맨 위를 구하지 못했을 때(git이 느리거나 실패) 원래 경로로 대신해 '다른 작업 트리'로 보고 옮기기를 허락한다.
  // 같은 작업 트리의 하위 폴더 세션일 수 있으므로 확인하지 못했으면 막고, 이유를 보인다.
  it('refuses when the top of a running session folder cannot be determined', async () => {
    tops['/ws'] = '/repo';
    gitStatus.mockImplementation(topsOf());
    const can = await setup([session('deep', { cwd: '/repo/pkg', title: 'deep one' })]);
    gitToplevel.mockRejectedValue(new Error('timeout'));
    const r = await can('/ws');
    expect(r.ok).toBe(false);
    expect(r.ok === false && r.reason).toContain('deep one');
    expect(r.ok === false && r.reason).toContain('could not check the folder');
    // 확인된 같은 작업 트리 세션이 함께 있으면 그 이유가 먼저다.
    list = [session('deep', { cwd: '/repo/pkg', title: 'deep one' }), session('same', { cwd: '/repo', title: 'same one' })];
    const store = await import('../../state/store');
    await store.refreshSessions('/ws');
    await flush();
    const r2 = await can('/ws');
    expect(r2.ok === false && r2.reason).toContain('same one');
  });

  // 잡는 결함: Git 저장소가 아닌 문서 폴더에서 도는 세션 하나가 '확인 못 함'으로 세어져, 다른 깨끗한 저장소의 브랜치 전환과 PR Checkout까지 막는다.
  it('does not let a session in a folder confirmed not to be a repository block other repos', async () => {
    gitStatus.mockImplementation(topsOf());
    const can = await setup([session('doc', { cwd: '/notes', title: 'notes' })]);
    gitToplevel.mockRejectedValue(new AppError('invalid', 'Git 저장소가 아니다', { reason: 'not-a-repo' }));
    expect(await can('/ws')).toEqual({ ok: true });
  });

  // 잡는 결함: 세션 폴더마다 상태 전체(gitStatus)를 읽어 느린 저장소에서 판정이 늦거나 실패한다. 세션 폴더는 가벼운 맨 위 조회만 쓴다.
  it('asks only for the top of session folders and reads the full status only for the folder being switched', async () => {
    tops['/repo/pkg'] = '/repo';
    gitStatus.mockImplementation(topsOf());
    tops['/ws'] = '/repo';
    const can = await setup([session('deep', { cwd: '/repo/pkg' }), session('shell', { cwd: '/elsewhere', model: null, kind: 'shell' })]);
    await can('/ws');
    expect(gitStatus.mock.calls.map((c) => c[0])).toEqual(['/ws']);
    expect(gitToplevel.mock.calls.map((c) => c[0])).toEqual(['/repo/pkg']);
  });
});
