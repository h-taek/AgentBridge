// store가 워크스페이스 목록을 core에 알리는 일과, 탭 닫기 확인(spec/02 2.2절). core 연결·앱 저장소는 가짜다.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { HostWorkspacesSetResult } from '@agentbridge/ui/protocol';

const setWorkspaces = vi.fn<(paths: string[]) => Promise<HostWorkspacesSetResult>>();
const settings = { confirmClose: true };
const confirmCalls: unknown[] = [];
let answer: string | null = 'close';

vi.mock('../core/client', () => ({
  setWorkspaces: (paths: string[]) => setWorkspaces(paths),
  request: vi.fn(async () => []),
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
}));
vi.mock('../app_store/api', () => ({
  readAppSettings: async () => ({ ...settings }),
  readWindowState: async () => null,
  writeWindowState: async () => {},
}));
vi.mock('../overlays', () => ({
  toast: vi.fn(async () => null),
  confirm: vi.fn(async (o: unknown) => {
    confirmCalls.push(o);
    return answer;
  }),
}));

const flush = () => new Promise((r) => setTimeout(r, 0));

async function fresh() {
  vi.resetModules();
  const registry = await import('../tabs/registry');
  // 작업 중인 세션 탭의 가짜: data.working이면 창 닫기 확인에 줄을 낸다.
  registry.registerTabKind<{ sessionId: string; working: boolean }>({
    id: 'session',
    icon: 'file',
    title: (t) => t.title,
    Body: () => null,
    serialize: (d) => d,
    restore: (j) => j as { sessionId: string; working: boolean },
    quitItem: async (t) => (t.data.working ? { label: t.title, workspace: 'a', harness: 'claude' } : null),
    beforeClose: async () => false,
  });
  const store = await import('../state/store');
  const actions = await import('./actions');
  return { store, actions };
}

beforeEach(() => {
  setWorkspaces.mockReset();
  setWorkspaces.mockImplementation(async (paths) => ({
    workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })),
  }));
  confirmCalls.length = 0;
  answer = 'close';
  settings.confirmClose = true;
});

describe('workspace list', () => {
  // 잡는 결함: 워크스페이스를 열고 닫아도 core에 알리지 않아(host.workspaces.set) 보드의 열림·닫힘과 세션 목록이 틀린다.
  it('tells the core about every change and takes the ids it answers', async () => {
    const { store } = await fresh();
    store.openWorkspace('/ws/a');
    store.openWorkspace('/ws/b');
    await flush();
    expect(setWorkspaces).toHaveBeenLastCalledWith(['/ws/a', '/ws/b']);
    expect(store.state.workspaces.map((w) => w.workspaceId)).toEqual(['id:/ws/a', 'id:/ws/b']);

    store.closeWorkspace('/ws/a');
    await flush();
    expect(setWorkspaces).toHaveBeenLastCalledWith(['/ws/b']);
  });
});

describe('closing several tabs', () => {
  async function setup() {
    const { store, actions } = await fresh();
    store.openWorkspace('/ws/a');
    for (const [id, working] of [
      ['s1', true],
      ['s2', true],
      ['s3', false],
    ] as const) {
      store.openTab('/ws/a', { id, kind: 'session', title: id, data: { sessionId: id, working } });
    }
    return { store, actions };
  }
  const openTabIds = (store: Awaited<ReturnType<typeof fresh>>['store']) =>
    store.state.workspaces.flatMap((w) => Object.values(w.groups).flatMap((g) => g.tabs.map((t) => t.id)));

  // 잡는 결함: 여럿 닫기에서 일하는 세션마다 확인 창이 따로 뜨거나, 취소해도 일부 탭이 닫힌다.
  it('asks once with every working session and closes nothing on cancel', async () => {
    const { store, actions } = await setup();
    answer = 'cancel';

    expect(await actions.requestCloseWorkspaces(['/ws/a'])).toBe(false);
    expect(confirmCalls).toHaveLength(1);
    expect((confirmCalls[0] as { list: { label: string }[] }).list.map((l) => l.label)).toEqual(['s1', 's2']);
    expect(store.state.workspaces).toHaveLength(1);

    expect(await actions.requestCloseTabs(['s1', 's2', 's3'])).toBe(false);
    expect(openTabIds(store)).toEqual(['s1', 's2', 's3']);

    answer = 'close';
    expect(await actions.requestCloseTabs(['s2', 's3'])).toBe(true);
    expect(openTabIds(store)).toEqual(['s1']);
  });

  // 잡는 결함: 앱 설정 '닫기 전 확인'을 꺼도 확인 창이 뜨거나 탭의 beforeClose가 닫기를 막는다.
  it('skips every confirmation when confirm-before-close is off', async () => {
    const { store, actions } = await setup();
    settings.confirmClose = false;

    expect(await actions.requestCloseTabs(['s1'])).toBe(true);
    expect(await actions.requestCloseTabs(['s2', 's3'])).toBe(true);
    expect(confirmCalls).toHaveLength(0);
    expect(openTabIds(store)).toEqual([]);
  });
});

describe('restored workspaces', () => {
  // 잡는 결함: 복원한 워크스페이스는 core가 같은 id를 돌려주면 세션 목록을 한 번도 받지 않아 왼쪽 목록이 빈 채로 남는다.
  it('fetches the session list even when the answered id equals the saved one', async () => {
    vi.resetModules();
    const client = await import('../core/client');
    const request = vi.mocked(client.request);
    request.mockClear();
    const api = await import('../app_store/api');
    vi.spyOn(api, 'readWindowState').mockResolvedValue({
      format: 1,
      workspaces: [{ path: '/ws/a', workspaceId: 'id:/ws/a', title: 'a', layout: { group: 'g' }, focusGroupId: 'g', groups: [{ id: 'g', activeTabId: null, tabs: [] }] }],
    });
    vi.spyOn(api, 'readAppSettings').mockResolvedValue({ restoreWindow: true } as never);
    const store = await import('../state/store');

    await store.restoreWindow();
    await flush();
    expect(request).toHaveBeenCalledWith('session.list', { workspaceId: 'id:/ws/a' });
  });
});
