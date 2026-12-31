// store가 워크스페이스 목록을 core에 알리는 일과, 탭 닫기 확인(spec/02 2.2절). core 연결·앱 저장소는 가짜다.
import { beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import type { HostWorkspacesSetResult } from '@ergane/ui/protocol';

const setWorkspaces = vi.fn<(paths: string[]) => Promise<HostWorkspacesSetResult>>();
const readyHandlers: ((e: { reconnected: boolean }) => void)[] = [];
const workspaceHandlers: ((r: HostWorkspacesSetResult) => void)[] = [];
const settings = { confirmClose: true };
const confirmCalls: unknown[] = [];
const eventHandlers = new Map<string, (p: unknown) => void>();
const sentKnown: string[][] = [];
let answer: string | null = 'close';

vi.mock('../core/client', () => ({
  setWorkspaces: (paths: string[], _device: string, known: string[]) => {
    sentKnown.push(known);
    return setWorkspaces(paths);
  },
  request: vi.fn(async () => []),
  connOf: () => ({ state: 'ready' }),
  on: (method: string, fn: (p: unknown) => void) => {
    eventHandlers.set(method, fn);
    return () => {};
  },
  onReady: (fn: (e: { reconnected: boolean }) => void) => {
    readyHandlers.push(fn);
    return () => {};
  },
  onWorkspaces: (fn: (r: HostWorkspacesSetResult) => void) => {
    workspaceHandlers.push(fn);
    return () => {};
  },
}));
vi.mock('../app_store/api', () => ({
  readAppSettings: async () => ({ ...settings }),
  readWindowState: async () => null,
  writeWindowState: async () => {},
}));
vi.mock('../overlays', () => ({
  overlayState: { dialog: () => null, menu: () => null },
  toast: vi.fn(async () => null),
  confirm: vi.fn(async (o: unknown) => {
    confirmCalls.push(o);
    return answer;
  }),
}));

const flush = () => new Promise((r) => setTimeout(r, 0));
const editorHooks: { onCollect?: (id: string) => boolean; changed?: (id: string) => boolean } = {};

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
  // 편집기 탭의 가짜: data.band면 닫으면 사라질 수정이 있다. editorHooks로 모으는 동안의 입력·저장 실패를 흉내 낸다.
  registry.registerTabKind<{ path: string; band: boolean }>({
    id: 'editor',
    icon: 'file',
    title: (t) => t.title,
    Body: () => null,
    serialize: (d) => d,
    restore: (j) => j as { path: string; band: boolean },
    discardItem: async (t) => {
      const failed = editorHooks.onCollect?.(t.id) ?? false;
      return t.data.band || failed ? { label: t.title, workspace: 'a' } : null;
    },
    changedSinceDiscard: (t) => editorHooks.changed?.(t.id) ?? false,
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
  eventHandlers.clear();
  sentKnown.length = 0;
  readyHandlers.length = 0;
  workspaceHandlers.length = 0;
  answer = 'close';
  settings.confirmClose = true;
  editorHooks.onCollect = undefined;
  editorHooks.changed = undefined;
});

describe('workspace list', () => {
  // 잡는 결함: 워크스페이스를 열거나 목록에서 빼도 core에 알리지 않아(host.workspaces.set) 보드의 열림·닫힘과 세션 목록이 틀린다.
  // 탭만 닫았는데 등록을 풀어 왼쪽 목록에 남은 워크스페이스의 세션 목록이 끊긴다.
  it('tells the core about every change and takes the ids it answers', async () => {
    const { store } = await fresh();
    store.openWorkspace('/ws/a');
    store.openWorkspace('/ws/b');
    await flush();
    expect(setWorkspaces).toHaveBeenLastCalledWith(['/ws/a', '/ws/b']);
    expect(store.state.workspaces.map((w) => w.workspaceId)).toEqual(['id:/ws/a', 'id:/ws/b']);

    // 탭만 닫으면 왼쪽 목록에 남아 core 등록도 그대로다. 목록에서 빼야 등록을 푼다.
    setWorkspaces.mockClear();
    store.closeWorkspace('/ws/a');
    await flush();
    expect(setWorkspaces).not.toHaveBeenCalled();
    store.forgetWorkspace('/ws/a');
    await flush();
    expect(setWorkspaces).toHaveBeenLastCalledWith(['/ws/b']);
  });

  // 잡는 결함: 목록 전송이 통째로 실패해도 새로 연 폴더가 화면에 남아, core가 모르는 워크스페이스에 세션을 만들려 한다.
  // 이미 확인된 워크스페이스의 id가 지워진다.
  it('rolls back newly opened folders when the whole request fails', async () => {
    const { store } = await fresh();
    store.openWorkspace('/ws/a');
    await flush();
    setWorkspaces.mockRejectedValueOnce(new Error('timeout'));
    store.openWorkspace('/ws/b');
    await flush();
    expect(store.state.workspaces.map((w) => [w.path, w.workspaceId])).toEqual([['/ws/a', 'id:/ws/a']]);
    expect(setWorkspaces).toHaveBeenLastCalledWith(['/ws/a']);
    const overlays = await import('../overlays');
    expect(vi.mocked(overlays.toast)).toHaveBeenCalledWith(expect.objectContaining({ kind: 'error' }));
  });

  // 잡는 결함: A·B를 연달아 열고 A의 답이 B를 보낸 뒤에 오면, 그 답이 확인하지 않은 B까지 확인된 것으로 쳐서 B의 전송이
  // 실패해도 B가 화면에 남는다.
  it('counts as confirmed only the paths an answer confirmed', async () => {
    const { store } = await fresh();
    const answers: { paths: string[]; ok: (r: HostWorkspacesSetResult) => void; fail: (e: Error) => void }[] = [];
    setWorkspaces.mockImplementation((paths) => new Promise((ok, fail) => answers.push({ paths, ok, fail })));
    store.openWorkspace('/ws/a');
    store.openWorkspace('/ws/b');
    await flush();
    answers[0].ok({ workspaces: [{ path: '/ws/a', workspaceId: 'id:/ws/a' }] });
    await flush();
    answers[1].fail(new Error('timeout'));
    await flush();
    expect(store.state.workspaces.map((w) => w.path)).toEqual(['/ws/a']);
  });

  // 잡는 결함: 채널(onWorkspaces)로 늦게 온 앞 목록의 답이 확인 목록을 뒤로 돌려, 그 뒤 전송이 실패하면 이미 확인된 B까지 되돌린다.
  it('ignores an older answer that arrives through the workspaces channel', async () => {
    const { store } = await fresh();
    store.connectStore();
    const answers: { ok: (r: HostWorkspacesSetResult) => void; fail: (e: Error) => void }[] = [];
    setWorkspaces.mockImplementation(() => new Promise((ok, fail) => answers.push({ ok, fail })));
    store.openWorkspace('/ws/a');
    store.openWorkspace('/ws/b');
    await flush();
    const ab = { workspaces: [{ path: '/ws/a', workspaceId: 'id:/ws/a' }, { path: '/ws/b', workspaceId: 'id:/ws/b' }] };
    answers[1].ok(ab);
    answers[0].ok(ab);
    await flush();
    // 앞 목록 [a]의 답이 채널로 늦게 온다.
    workspaceHandlers.forEach((fn) => fn({ workspaces: [{ path: '/ws/a', workspaceId: 'id:/ws/a' }] }));
    await flush();
    store.openWorkspace('/ws/c');
    await flush();
    answers[2].fail(new Error('timeout'));
    await flush();
    expect(store.state.workspaces.map((w) => w.path)).toEqual(['/ws/a', '/ws/b']);
  });

  // 잡는 결함: 확인된 폴더를 목록에서 빼는 전송이 실패하면 화면에서만 사라지고 core는 계속 그 워크스페이스를 연 것으로 안다.
  // 다시 붙을 때 지금 목록을 다시 보내야 한다.
  it('sends the list again on reconnect after removing failed to reach the core', async () => {
    const { store } = await fresh();
    store.connectStore();
    store.openWorkspace('/ws/a');
    store.openWorkspace('/ws/b');
    await flush();
    setWorkspaces.mockRejectedValueOnce(new Error('disconnected'));
    store.forgetWorkspace('/ws/b');
    await flush();
    setWorkspaces.mockClear();
    readyHandlers.forEach((fn) => fn({ reconnected: true }));
    await flush();
    expect(setWorkspaces).toHaveBeenCalledWith(['/ws/a']);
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

  // 잡는 결함: 고정된 탭이 ⌘W나 여럿 닫기로 닫히거나, 다른 탭이 그 앞에 놓인다. 워크스페이스를 닫을 때 고정된 세션이 함께 끝나는
  // 것을 알리지 않는다. 워크스페이스를 열어도 고정된 세션의 탭이 열리지 않는다.
  it('opens pinned sessions, keeps a pinned tab first and open, and names it before closing the workspace', async () => {
    const { store, actions } = await setup();
    const { request } = await import('../core/client');
    const pinned = (sessionId: string, title: string) => ({ sessionId, title, model: 'claude', pinnedAt: `2026-12-28T00:00:00Z${sessionId}` });
    vi.mocked(request).mockImplementation((async (m: string) => (m === 'session.list' ? [pinned('s3', '코디')] : [])) as never);
    onTestFinished(() => void vi.mocked(request).mockImplementation(async () => [] as never));
    await flush();
    await store.refreshSessions('/ws/a');
    expect(openTabIds(store)).toEqual(['s3', 's1', 's2']);
    const group = Object.values(store.state.workspaces[0].groups)[0];
    store.moveTab('s1', group.id, 0);
    expect(openTabIds(store)).toEqual(['s3', 's1', 's2']);

    expect(await actions.requestCloseTabs(['s3'])).toBe(false);
    expect(await actions.requestCloseTabs(['s3', 's1', 's2'])).toBe(true);
    expect(openTabIds(store)).toEqual(['s3']);
    confirmCalls.length = 0;
    answer = 'cancel';
    expect(await actions.requestCloseWorkspaces(['/ws/a'])).toBe(false);
    expect(confirmCalls).toMatchObject([{ title: expect.stringMatching(/고정|pinned/), list: [{ label: '코디' }] }]);

    answer = 'close';
    expect(await actions.requestCloseWorkspaces(['/ws/a'])).toBe(true);
    store.openWorkspace('/ws/a');
    expect(store.findSessionTab('s3')).not.toBeNull();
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

describe('closing remote tabs', () => {
  // 잡는 결함: 원격 터미널을 닫으면 다시 찾을 길 없이 원격 기기에 남는다. 에이전트 세션은 '화면만 닫기'를 골랐는데 끝나거나, '세션 종료'를
  // 골라도 남거나, 취소했는데 터미널이 끝난다.
  it('ends terminals at once and agent sessions only when chosen', async () => {
    const { store, actions } = await fresh();
    const { request } = await import('../core/client');
    const { noteSession } = await import('../core/sessionDevice');
    const ended = () => vi.mocked(request).mock.calls.flatMap(([m, p]) => (m === 'session.end' ? [(p as { sessionId: string }).sessionId] : []));
    vi.mocked(request).mockClear();
    const ws = 'ssh://mini/ws/a';
    store.openWorkspace(ws);
    const open = (id: string, kind: 'session' | 'terminal') => {
      noteSession(id, 'mini');
      store.openTab(ws, { id, kind, title: id, data: { sessionId: id } });
    };
    open('term', 'terminal');
    open('agent', 'session');

    answer = 'cancel';
    expect(await actions.requestCloseWorkspaces([ws])).toBe(false);
    expect(ended()).toEqual([]);
    expect(confirmCalls).toHaveLength(1);

    expect(await actions.requestCloseTabs(['term'])).toBe(true);
    expect(confirmCalls).toHaveLength(1);
    expect(ended()).toEqual(['term']);

    answer = 'keep';
    expect(await actions.requestCloseWorkspaces([ws])).toBe(true);
    expect(ended()).toEqual(['term']);

    store.openWorkspace(ws);
    open('agent2', 'session');
    answer = 'end';
    expect(await actions.requestCloseWorkspaces([ws])).toBe(true);
    expect(ended()).toEqual(['term', 'agent2']);
  });
});

describe('closing unsaved edits', () => {
  const lineLabels = (o: unknown) =>
    (o as { list: ({ label: string } | { header: string })[] }).list.map((l) => ('header' in l ? `#${l.header}` : l.label));

  // 잡는 결함: 앱 설정 '닫기 전 확인'을 끄면 바깥 변경과 어긋난 내 수정이 묻지도 않고 버려진다(VS Code는 늘 묻는다).
  it('asks before discarding edits even when confirm-before-close is off', async () => {
    const { store, actions } = await fresh();
    settings.confirmClose = false;
    store.openWorkspace('/ws/a');
    store.openTab('/ws/a', { id: 'e1', kind: 'editor', title: 'x.ts', data: { path: '/ws/a/x.ts', band: true } });
    answer = 'cancel';

    expect(await actions.requestCloseTabs(['e1'])).toBe(false);
    expect(confirmCalls).toHaveLength(1);
    expect(lineLabels(confirmCalls[0])).toEqual(['x.ts']);
    expect(store.state.workspaces[0].groups[store.state.workspaces[0].focusGroupId].tabs.map((t) => t.id)).toEqual(['e1']);
  });

  // 잡는 결함: 일하는 세션과 버릴 수정이 함께 있으면 확인 창이 두 번 뜨거나 한쪽 줄이 빠진다(spec/02 2.2절: 한 창에 모은다).
  it('puts working sessions and unsaved edits in one dialog with a header each', async () => {
    const { store, actions } = await fresh();
    store.openWorkspace('/ws/a');
    store.openTab('/ws/a', { id: 's1', kind: 'session', title: 's1', data: { sessionId: 's1', working: true } });
    store.openTab('/ws/a', { id: 'e1', kind: 'editor', title: 'x.ts', data: { path: '/ws/a/x.ts', band: true } });
    store.openTab('/ws/a', { id: 'e2', kind: 'editor', title: 'y.ts', data: { path: '/ws/a/y.ts', band: false } });
    answer = 'cancel';

    expect(await actions.requestCloseWorkspaces(['/ws/a'])).toBe(false);
    expect(confirmCalls).toHaveLength(1);
    const { t } = await import('../i18n');
    expect(lineLabels(confirmCalls[0])).toEqual([
      `#${t('shell.close.sessionsHeader')}`,
      's1',
      `#${t('shell.close.discardsHeader')}`,
      'x.ts',
    ]);
  });

  // 잡는 결함: 창 닫기(⌘Q)에서 설정이 꺼져 있으면 버릴 수정을 묻지 않고 끝낸다.
  it('asks on quit when confirm-before-close is off', async () => {
    const { store } = await fresh();
    const { startQuitGuard } = await import('./quit');
    settings.confirmClose = false;
    store.openWorkspace('/ws/a');
    store.openTab('/ws/a', { id: 'e1', kind: 'editor', title: 'x.ts', data: { path: '/ws/a/x.ts', band: true } });
    answer = 'cancel';
    let request: (id: number) => void = () => {};
    const calls: string[] = [];
    startQuitGuard(
      {
        generation: async () => 1,
        setGuard: async () => true,
        ack: async () => true,
        cancel: async (id) => void calls.push(`cancel:${id}`),
        proceed: async (id) => void calls.push(`continue:${id}`),
        onRequested: async (fn) => {
          request = fn;
          return () => {};
        },
      },
      undefined,
      { readyState: 'complete', defaultView: null } as unknown as Document,
    );
    await flush();
    request(1);
    for (let i = 0; i < 5; i++) await flush();
    expect(confirmCalls).toHaveLength(1);
    expect(lineLabels(confirmCalls[0])).toEqual(['x.ts']);
    expect(calls).toEqual(['cancel:1']);
  });
});

describe('settling edits right before closing', () => {
  // 잡는 결함: 저장을 마친 뒤 확정 전에 더 친 글을 다시 모으지 않고 워크스페이스를 닫아, 뿌리가 풀린 뒤의 쓰기가 거절되어
  // 그 글을 잃는다. 다시 모을 때 새로 생긴 줄(저장 실패)도 묻는다.
  it('collects again before the workspace closes when an editor changed after collecting', async () => {
    const { store, actions } = await fresh();
    store.openWorkspace('/ws/a');
    store.openTab('/ws/a', { id: 'e1', kind: 'editor', title: 'x.ts', data: { path: '/ws/a/x.ts', band: false } });
    let edits = 1;
    let seen = 0;
    const openWhenCollected: number[] = [];
    editorHooks.onCollect = () => {
      openWhenCollected.push(store.state.workspaces.length);
      seen = edits;
      // 첫 모으기 뒤에 한 번 더 친다. 두 번째 모으기의 저장은 실패한다.
      if (openWhenCollected.length === 1) edits++;
      return openWhenCollected.length === 2;
    };
    editorHooks.changed = () => edits !== seen;
    answer = 'cancel';

    expect(await actions.requestCloseWorkspaces(['/ws/a'])).toBe(false);
    expect(openWhenCollected).toEqual([1, 1]);
    expect(confirmCalls).toHaveLength(1);
    expect(store.state.workspaces).toHaveLength(1);
  });
});

describe('edits that keep coming while closing', () => {
  function editorTab(store: Awaited<ReturnType<typeof fresh>>['store']) {
    store.openWorkspace('/ws/a');
    store.openTab('/ws/a', { id: 'e1', kind: 'editor', title: 'x.ts', data: { path: '/ws/a/x.ts', band: false } });
    editorHooks.onCollect = () => false;
    editorHooks.changed = () => true;
  }

  // 잡는 결함: 다시 모으기를 다 써도 새 수정이 이어지면 그냥 닫아, 뿌리가 풀린 뒤의 마지막 쓰기가 거절되어 그 수정을 잃는다.
  it('keeps the workspace open and says why', async () => {
    const { store, actions } = await fresh();
    editorTab(store);
    expect(await actions.requestCloseWorkspaces(['/ws/a'])).toBe(false);
    expect(store.state.workspaces).toHaveLength(1);
    const overlays = await import('../overlays');
    const { t } = await import('../i18n');
    expect(vi.mocked(overlays.toast)).toHaveBeenCalledWith(expect.objectContaining({ message: t('shell.close.stillEditing') }));
  });

  // 잡는 결함: 앱 종료도 수정이 이어진다고 거절해, 종료가 영영 되지 않는다(종료는 편집기를 잠그고 마지막 저장을 한다).
  it('lets the app quit', async () => {
    const { store } = await fresh();
    const { startQuitGuard } = await import('./quit');
    editorTab(store);
    let request: (id: number) => void = () => {};
    const calls: string[] = [];
    startQuitGuard(
      {
        generation: async () => 1,
        setGuard: async () => true,
        ack: async () => true,
        cancel: async (id) => void calls.push(`cancel:${id}`),
        proceed: async (id) => void calls.push(`continue:${id}`),
        onRequested: async (fn) => {
          request = fn;
          return () => {};
        },
      },
      undefined,
      { readyState: 'complete', defaultView: null } as unknown as Document,
    );
    await flush();
    request(1);
    for (let i = 0; i < 10; i++) await flush();
    expect(calls).toEqual(['continue:1']);
  });
});

describe('closing the workspace from the settings screen', () => {
  // 잡는 결함: 설정 화면에서 ⇧⌘W가 아무 일도 안 한다. 마지막 워크스페이스를 닫으면 새 세션 화면으로 가야 한다(spec/02 6.2절).
  it('closes the last workspace with Shift+Cmd+W and shows the new session screen', async () => {
    const { store } = await fresh();
    const { listenKeybindings } = await import('../commands/registry');
    await import('./commands');
    const off = listenKeybindings();
    store.openWorkspace('/ws/a');
    store.setCenter('settings');
    await flush();
    window.dispatchEvent(new KeyboardEvent('keydown', { code: 'KeyW', key: 'W', shiftKey: true, metaKey: true, bubbles: true, cancelable: true }));
    await flush();
    await flush();
    expect(store.state.workspaces).toEqual([]);
    expect(store.state.center).toBe('new-session');
    off();
  });
});

describe('a project deleted from another screen', () => {
  const editor = (id: string, band: boolean) => ({ id, kind: 'editor' as const, title: `${id}.ts`, data: { path: `/ws/a/${id}.ts`, band } });

  // 잡는 결함: 다른 화면이 지우려 할 때 저장하지 못한 수정이 있는데 마쳤다고 답해 그 수정과 함께 지워지거나, 저장 단계에서 벌써
  // 탭을 닫거나, 닫기 단계에서 목록에 남긴다. 저장은 묻지 않는다(spec/02 6.1절).
  it('saves first, reports what it could not save, and closes only when told to', async () => {
    const { store } = await fresh();
    const { connectRelease } = await import('./release');
    const request = vi.mocked((await import('../core/client')).request);
    request.mockClear();
    connectRelease();
    store.openTab('/ws/a', editor('x', true));
    await flush();
    const release = async (requestId: string, phase: 'save' | 'close') => {
      eventHandlers.get('workspace.release')!({ requestId, workspaceId: 'id:/ws/a', phase });
      await flush();
    };
    const replies = () => request.mock.calls.filter(([m]) => m === 'workspace.released').map(([, p]) => p);

    await release('r1', 'save');
    expect(replies()).toEqual([{ requestId: 'r1', unsaved: ['x.ts'] }]);
    expect(store.state.listed).toEqual(['/ws/a']);

    store.closeTab('x');
    store.openTab('/ws/a', editor('y', false));
    await release('r2', 'save');
    expect(store.state.workspaces.map((w) => w.path)).toEqual(['/ws/a']);
    await release('r3', 'close');
    expect(replies().slice(1)).toEqual([
      { requestId: 'r2', unsaved: [] },
      { requestId: 'r3', unsaved: [] },
    ]);
    expect(store.state.listed).toEqual([]);
    expect(confirmCalls).toEqual([]);
  });

  // 잡는 결함: 이미 아는 프로젝트의 id를 함께 보내지 않아 지운 프로젝트를 core가 다시 만들거나, 지웠다는 답을 막힌 폴더로 여겨
  // 알림을 띄우거나 목록에 남긴다.
  it('sends the ids it knows and drops a project answered as deleted', async () => {
    const { store } = await fresh();
    const { connectRelease } = await import('./release');
    const toast = vi.mocked((await import('../overlays')).toast);
    toast.mockClear();
    connectRelease();
    store.openWorkspace('/ws/a');
    await flush();
    setWorkspaces.mockImplementation(async (paths) => ({
      workspaces: paths.map((path) =>
        path === '/ws/a' ? { path, workspaceId: null, deleted: true } : { path, workspaceId: `id:${path}` },
      ),
    }));
    store.openWorkspace('/ws/b');
    await flush();
    await flush();
    expect(sentKnown.at(-2)).toEqual(['id:/ws/a']);
    expect(store.state.listed).toEqual(['/ws/b']);
    expect(toast).not.toHaveBeenCalled();
  });
});

describe('panel widths', () => {
  // 잡는 결함: 창이 960px인데 왼쪽 480·오른쪽 500을 되살리거나, 창을 줄여도 패널 폭이 그대로라 가운데가 0px이 된다.
  // 끄는 쪽이 아니면 오른쪽부터(최소 200까지), 그다음 왼쪽(최소 264까지) 줄여 가운데 400px을 남긴다.
  it('leaves the center at least 400px on restore and on window resize', async () => {
    const width = (w: number) => Object.defineProperty(window, 'innerWidth', { value: w, configurable: true });
    vi.resetModules();
    const api = await import('../app_store/api');
    const saved = (left: number, right: number) => ({
      format: 1,
      workspaces: [],
      rightPanel: { open: true, side: 'files', width: right },
      left: { open: true, width: left },
    });
    vi.spyOn(api, 'readAppSettings').mockResolvedValue({ restoreWindow: true } as never);
    vi.spyOn(api, 'readWindowState').mockResolvedValue(saved(480, 500));
    const store = await import('../state/store');
    store.connectStore();
    width(960);
    await store.restoreWindow();
    // 960 - 400 = 560: 오른쪽을 최소 200으로, 남는 360이 왼쪽이다.
    expect([store.state.left.width, store.state.rightPanel.width]).toEqual([360, 200]);

    width(1400);
    store.setRightPanel({ width: 500 });
    store.setLeft({ width: 480 });
    width(1300);
    window.dispatchEvent(new Event('resize'));
    // 넘친 80을 오른쪽에서 줄인다.
    expect([store.state.left.width, store.state.rightPanel.width]).toEqual([480, 420]);
    width(1024);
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

describe('quitting', () => {
  // 잡는 결함: 종료를 승인하면 400ms 뒤로 미룬 창 상태 저장이 쓰이기 전에 앱이 끝나, 마지막 변경(방금 연 탭)이 복원되지 않는다.
  it('writes the pending window state before it ends', async () => {
    vi.resetModules();
    const api = await import('../app_store/api');
    let written: unknown = null;
    let finishWrite: () => void = () => {};
    vi.spyOn(api, 'readAppSettings').mockResolvedValue({ restoreWindow: false, confirmClose: false } as never);
    vi.spyOn(api, 'writeWindowState').mockImplementation(
      (v: unknown) =>
        new Promise<void>((r) => {
          written = v;
          finishWrite = r;
        }),
    );
    const store = await import('../state/store');
    const { startQuitGuard } = await import('./quit');
    await store.restoreWindow();
    let request: (id: number) => void = () => {};
    const calls: string[] = [];
    startQuitGuard(
      {
        generation: async () => 1,
        setGuard: async () => true,
        ack: async () => true,
        cancel: async () => {},
        proceed: async (id) => void calls.push(`continue:${id}`),
        onRequested: async (fn) => {
          request = fn;
          return () => {};
        },
      },
      { ask: async () => true },
      { readyState: 'complete', defaultView: null } as unknown as Document,
    );
    await flush();
    store.openWorkspace('/ws/last');
    request(1);
    await flush();
    expect(JSON.stringify(written)).toContain('/ws/last');
    expect(calls).toEqual([]);
    finishWrite();
    await flush();
    expect(calls).toEqual(['continue:1']);
  });
});

describe('saving', () => {
  // 잡는 결함: 앞 저장을 쓰는 중에 종료 직전 저장이 같이 돌아, 늦게 끝난 앞 저장이 최신 상태를 덮어쓴다.
  it('queues writes so the last one written is the latest state', async () => {
    vi.resetModules();
    const api = await import('../app_store/api');
    // 앞 시험의 store가 남긴 저장 타이머도 이 가짜로 올 수 있어 이 시험의 워크스페이스가 든 쓰기만 센다.
    const writes: { value: string; done: () => void }[] = [];
    vi.spyOn(api, 'readAppSettings').mockResolvedValue({ restoreWindow: false } as never);
    vi.spyOn(api, 'writeWindowState').mockImplementation((v: unknown) => {
      const value = JSON.stringify(v);
      return new Promise<void>((done) => {
        if (value.includes('/ws/first')) writes.push({ value, done });
        else done();
      });
    });
    const store = await import('../state/store');
    await store.restoreWindow();
    store.openWorkspace('/ws/first');
    await new Promise((r) => setTimeout(r, 450));
    expect(writes).toHaveLength(1);

    store.openWorkspace('/ws/second');
    const flushed = store.flushSave();
    await flush();
    expect(writes).toHaveLength(1);
    writes[0].done();
    await flush();
    expect(writes).toHaveLength(2);
    expect(writes[1].value).toContain('/ws/second');
    writes[1].done();
    await flushed;
  });
});

describe('reload window', () => {
  // 잡는 결함: 창을 다시 불러올 때 저장하지 못한 편집기 수정을 묻지 않고 날리거나, 취소해도 다시 불러온다. 작업 중인 세션은
  // 끊기지 않으므로(core에서 돈다) 묻지 않는다.
  it('asks only about unsaved edits, and reloads unless cancelled', async () => {
    const { store, actions } = await fresh();
    store.openWorkspace('/ws/a');
    store.openTab('/ws/a', { id: 's1', kind: 'session', title: 's1', data: { sessionId: 's1', working: true } });
    const reload = vi.fn();

    await actions.reloadWindow(reload);
    expect(confirmCalls).toHaveLength(0);
    expect(reload).toHaveBeenCalledTimes(1);

    store.openTab('/ws/a', { id: 'e1', kind: 'editor', title: 'x.ts', data: { path: '/ws/a/x.ts', band: true } });
    answer = 'cancel';
    await actions.reloadWindow(reload);
    expect(confirmCalls).toHaveLength(1);
    expect(reload).toHaveBeenCalledTimes(1);
  });
});
