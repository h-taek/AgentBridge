// 페이지가 여는 새 창(spec/02 6.3절 · 6.10절). 백엔드 이벤트를 넣고 탭 배치와 초점을 본다. 웹뷰와 core 연결은 가짜다.
import { describe, expect, it, vi } from 'vitest';
import type { BrowserEvent } from './api';

const m = vi.hoisted(() => ({ send: (() => undefined) as (e: BrowserEvent) => void, sessions: [] as unknown[] }));

vi.mock('./api', () => ({
  onAnyEvent: (fn: (e: BrowserEvent) => void) => (m.send = fn),
  markBorn: () => undefined,
  close: async () => undefined,
}));
vi.mock('./FileViewer', () => ({ viewerFile: async () => null }));
vi.mock('../../core/client', () => ({
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
  request: async () => m.sessions,
  on: () => () => undefined,
  onReady: () => () => undefined,
  onWorkspaces: () => () => undefined,
  conn: () => ({ epoch: 1, state: 'ready' }),
  connOf: () => ({ epoch: 1, state: 'ready' }),
}));
vi.mock('../../app_store/api', () => ({ readAppSettings: async () => ({}), readWindowState: async () => null, writeWindowState: async () => undefined }));

const WS = '/ws/a';

async function setup(sessions: unknown[] = []) {
  m.sessions = sessions;
  vi.resetModules();
  const store = await import('../../state/store');
  const owners = await import('./agent/owners');
  const { startPopups } = await import('./popups');
  startPopups();
  store.openWorkspace(WS);
  await vi.waitFor(() => expect(store.state.sessions[WS]).toHaveLength(sessions.length));
  const web = (id: string) => store.openTab(WS, { id, kind: 'browser', title: '', data: { address: `https://${id}.test/` } });
  web('login');
  web('other');
  store.focusTab('login');
  /** 칸마다 탭 순서. 보는 탭에 `*`, 초점 칸에 `>`를 붙인다. */
  const layout = () => {
    const w = store.state.workspaces[0];
    return Object.values(w.groups).map((g) => `${g.id === w.focusGroupId ? '>' : ''}${g.tabs.map((t) => (t.id === g.activeTabId ? '*' : '') + t.id).join(' ')}`);
  };
  return { store, owners, layout };
}

describe('popups', () => {
  // 잡는 결함: 로그인 새 창이 스스로 닫힌 뒤 원래 탭이 아니라 이웃 탭이 보인다.
  it('opens next to the opener and returns to it when the page closes itself', async () => {
    const { layout } = await setup();
    m.send({ type: 'popup', id: 'login', popup: 'pop', link: false });
    expect(layout()).toEqual(['>login *pop other']);
    m.send({ type: 'closed', id: 'pop' });
    expect(layout()).toEqual(['>*login other']);
  });

  // 잡는 결함: 다른 칸에서 일하는 동안 옆 칸의 페이지가 연 새 창이 초점을 가져간다.
  it('does not take the focus when the opener is not the focused tab', async () => {
    const { store, layout } = await setup();
    store.splitGroup(store.state.workspaces[0].focusGroupId, 'row', 'other');
    m.send({ type: 'popup', id: 'login', popup: 'pop', link: false });
    expect(layout()).toEqual(['*login pop', '>*other']);
  });

  // 잡는 결함: 에이전트가 누른 새 창이 사용자가 보던 탭을 바꾸거나, 그 에이전트의 탭으로 남지 않는다. 끝난 세션의 탭은 사용자의 탭이다.
  it.each([
    { running: true, tabs: '>*login pop other', owner: 's1' },
    { running: false, tabs: '>login *pop other', owner: undefined },
  ])('keeps a popup of an agent tab behind (running: $running)', async ({ running, tabs, owner }) => {
    const { owners, layout } = await setup([{ sessionId: 's1', running }]);
    owners.grant('login', { sessionId: 's1' });
    m.send({ type: 'popup', id: 'login', popup: 'pop', link: false });
    expect(layout()).toEqual([tabs]);
    expect(owners.ownerOf('pop')?.sessionId).toBe(owner);
  });

  // 잡는 결함: 사용자가 연 탭의 페이지가 `window.close()`를 불러 탭을 없앤다.
  it('ignores a close from a tab that no page opened', async () => {
    const { layout } = await setup();
    m.send({ type: 'closed', id: 'login' });
    expect(layout()).toEqual(['>*login other']);
  });
});
