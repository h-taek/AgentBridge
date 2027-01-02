// 브랜치를 옮기기 전에 묻기: 그 작업 트리에서 턴이 도는 세션. core 연결·git 백엔드는 가짜다.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { SessionListItem } from '@ergane/ui/protocol';

let list: SessionListItem[] = [];
const gitToplevel = vi.fn<(cwd: string) => Promise<string>>();
const confirm = vi.fn<(o: { list?: unknown[] }) => Promise<string | null>>();
vi.mock('./api', () => ({ gitToplevel: (cwd: string) => gitToplevel(cwd) }));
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
vi.mock('../../overlays', () => ({ toast: async () => null, openMenu: async () => null, openPopover: () => () => {}, confirm: (o: { list?: unknown[] }) => confirm(o) }));

const flush = () => new Promise((r) => setTimeout(r, 0));
const session = (id: string, over: Partial<SessionListItem> = {}): SessionListItem => ({
  sessionId: id,
  model: 'claude',
  modelSessionId: null,
  createdAt: '2026-12-01T00:00:00Z',
  closedAt: null,
  running: true,
  activity: 'running',
  cwd: '/ws',
  viewers: 0,
  title: id,
  ...over,
});
async function setup(sessions: SessionListItem[]) {
  vi.resetModules();
  list = sessions;
  const store = await import('../../state/store');
  store.openWorkspace('/ws');
  await flush();
  await store.refreshSessions('/ws');
  await flush();
  return (await import('./guard')).confirmSwitch;
}

// 폴더 → 작업 트리 맨 위(git rev-parse --show-toplevel). 없으면 폴더 자신이다.
const tops: Record<string, string> = { '/ws': '/repo', '/repo/pkg': '/repo', '/link/to/repo': '/repo' };

beforeEach(() => {
  gitToplevel.mockReset();
  gitToplevel.mockImplementation(async (cwd) => tops[cwd] ?? cwd);
  confirm.mockReset();
});

describe('confirmSwitch', () => {
  // 잡는 결함: 에이전트가 파일을 고치는 중인데 묻지 않고 옮긴다. 취소했는데 옮긴다. 같은 작업 트리의 하위 폴더나 링크로 닿는 세션을 놓친다.
  it('asks while a session is working anywhere in the working tree, and follows the answer', async () => {
    const ask = await setup([
      session('a', { cwd: '/repo' }),
      session('b', { cwd: '/repo/pkg' }),
      session('c', { cwd: '/link/to/repo' }),
    ]);
    for (const [choice, want] of [['switch', true], ['cancel', false], [null, false]] as const) {
      confirm.mockResolvedValueOnce(choice);
      expect(await ask('/ws')).toBe(want);
    }
    expect(confirm.mock.calls[0][0].list).toEqual(['a', 'b', 'c']);
  });

  // 잡는 결함: 쉬는 세션(늘 켜 두는 코디네이터), 터미널, 제 worktree에서 도는 서브 때문에 옮길 때마다 묻는다.
  it('does not ask for idle sessions, terminals, subs in their own worktree or folders git cannot read', async () => {
    const ask = await setup([
      session('idle', { cwd: '/repo', activity: 'idle' }),
      session('sh', { cwd: '/repo', model: null, kind: 'shell' }),
      session('sub', { cwd: '/repo/trees/x' }),
      session('doc', { cwd: '/notes' }),
    ]);
    gitToplevel.mockImplementation(async (cwd) => {
      if (cwd === '/notes') throw new Error('not a repo');
      return tops[cwd] ?? cwd;
    });
    expect(await ask('/ws')).toBe(true);
    expect(confirm).not.toHaveBeenCalled();
  });
});
