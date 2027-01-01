// 세션이 끝났을 때의 탭과 알림(spec/02 2.2절). core 연결 · 앱 저장소 · 알림은 가짜다.
import { expect, it, vi } from 'vitest';
import { setLanguage } from '../../i18n';

const f = vi.hoisted(() => ({
  handlers: new Map<string, (p: unknown) => void>(),
  toasts: [] as unknown[],
  items: [] as unknown[],
}));
vi.mock('../../core/client', () => ({
  conn: () => ({ epoch: 1, state: 'ready' }),
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
  request: async (m: string) => (m === 'session.list' ? f.items : { workspaces: [] }),
  on: (method: string, fn: (p: unknown) => void) => (f.handlers.set(method, fn), () => undefined),
  onReady: () => () => undefined,
  onWorkspaces: () => () => undefined,
}));
vi.mock('../../app_store/api', () => ({ readWindowState: async () => null, writeWindowState: async () => undefined }));
vi.mock('../../overlays', () => ({ toast: async (o: unknown) => (f.toasts.push(o), null) }));

// 잡는 결함: 세션이 끝났는데 탭이 죽은 화면으로 남거나, 고정된 세션의 탭이 닫히자마자 다시 열린다. 비정상 종료를 알리지 않거나,
// 정상 종료 · 우리가 끝낸 것 · 셸(종료 코드가 마지막 명령의 것)에도 알린다.
it('세션이 끝나면 탭을 닫고, 하니스가 스스로 0이 아닌 코드로 끝났을 때만 알린다', async () => {
  setLanguage('ko');
  const store = await import('../../state/store');
  const { startSessionEvents } = await import('./events');
  startSessionEvents();
  const item = (sessionId: string, model: string | null, more = {}) => ({ sessionId, model, title: sessionId, cwd: '/ws', running: true, activity: 'idle', createdAt: '2027-01-01T00:00:00Z', ...more });
  f.items = [item('crash', 'claude', { pinnedAt: '2027-01-01T00:00:00Z' }), item('quit', 'codex'), item('stopped', 'agy'), item('shell', null)];
  store.openWorkspace('/ws');
  await vi.waitFor(() => expect(store.findSessionTab('crash')).not.toBeNull());
  for (const id of ['quit', 'stopped', 'shell']) await store.openSessionTab(id, { focus: false });

  const exits = [
    { sessionId: 'crash', code: 137, spontaneous: true },
    { sessionId: 'quit', code: 0, spontaneous: true },
    { sessionId: 'stopped', code: 143 },
    { sessionId: 'shell', code: 1, spontaneous: true },
  ];
  for (const p of exits) {
    expect(store.findSessionTab(p.sessionId)).not.toBeNull();
    f.handlers.get('session.exit')?.(p);
  }
  await store.refreshSessions('/ws');

  expect(exits.filter((p) => store.findSessionTab(p.sessionId))).toEqual([]);
  expect(f.toasts).toEqual([{ kind: 'warn', message: '세션이 비정상 종료되었습니다.', detail: 'Claude · 오류 코드 137' }]);
});
