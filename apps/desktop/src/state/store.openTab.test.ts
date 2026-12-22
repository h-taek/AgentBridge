// core가 이 화면에 세션 탭을 열라고 할 때(session.openTab). core 연결·앱 저장소는 가짜다.
import { expect, it, vi } from 'vitest';

const listed: Record<string, unknown[]> = { 'id:/new': [{ sessionId: 's9', model: 'claude', createdAt: '2026-12-01T00:00:00Z', closedAt: null }] };
vi.mock('../core/client', () => ({
  conn: () => ({ epoch: 1, state: 'ready' }),
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
  request: vi.fn(async (m: string, p: { workspaceId?: string }) =>
    m === 'workspace.list'
      ? { workspaces: [{ workspacePath: '/new', title: 'new', workspaceId: 'id:/new' }] }
      : (listed[p.workspaceId ?? ''] ?? []),
  ),
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
}));
vi.mock('../app_store/api', () => ({ readWindowState: async () => null, writeWindowState: async () => {} }));
vi.mock('../overlays', () => ({ toast: vi.fn(async () => null) }));

// 잡는 결함: 다른 기기가 이 앱이 모르는 폴더에서 세션을 띄우면 탭이 열리지 않아, 끝낼 곳 없는 세션이 계속 돈다(spec/03 7.4절).
it('opens the tab of a session in a workspace this app has never seen, without taking focus', async () => {
  const store = await import('./store');
  store.openWorkspace('/ws');
  await store.openSessionTab('s9', { focus: false });
  expect(store.findSessionTab('s9')?.path).toBe('/new');
  expect(store.state.focusPath).toBe('/ws');
});
