// 탭 몸체의 수명(spec/02 2.1절: 세션을 전환해도 다른 탭의 프로세스는 유지된다). 세션 탭 몸체는 onCleanup에서 detach하므로,
// 다른 워크스페이스를 닫거나 그룹을 나누거나 탭을 옮겨도 남은 탭의 몸체가 다시 마운트되면 안 된다.
import { describe, expect, it, vi } from 'vitest';

vi.mock('../core/client', () => ({
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
  request: vi.fn(async () => []),
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
  conn: () => ({ epoch: 1, state: 'ready' }),
  connOf: () => ({ epoch: 1, state: 'ready' }),
}));
vi.mock('../app_store/api', () => ({
  readAppSettings: async () => ({ confirmClose: false }),
  readWindowState: async () => null,
  writeWindowState: async () => {},
}));

const flush = () => new Promise((r) => setTimeout(r, 0));

describe('tab bodies', () => {
  // 잡는 결함: 워크스페이스 배열이 위치로 맞춰지거나 그룹 배치가 바뀌면 남은 탭의 몸체가 다른 렌더 자리로 옮겨 가며
  // 다시 마운트돼, 세션 탭이 detach해 다른 세션이 끝난다.
  it('survive closing another workspace, splitting and moving tabs', async () => {
    vi.resetModules();
    const mounts: string[] = [];
    const cleanups: string[] = [];
    // 몸체의 onCleanup은 Stage와 같은 Solid 인스턴스여야 소유자에 붙는다(resetModules 뒤에 불러온다).
    const { onCleanup, onMount } = await import('solid-js');
    const registry = await import('../tabs/registry');
    registry.registerTabKind<Record<string, never>>({
      id: 'probe',
      icon: 'file',
      title: (t) => t.title,
      Body: (props) => {
        // eslint-disable-next-line solid/reactivity -- onMount를 resetModules 뒤 동적으로 불러와 규칙이 알아보지 못한다.
        onMount(() => {
          const id = props.tab.id;
          mounts.push(id);
          onCleanup(() => cleanups.push(id));
        });
        return <div class="probe-body">{props.tab.id}</div>;
      },
      serialize: (d) => d,
      restore: () => ({}),
    });
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { Stage } = await import('./Stage');
    const { Bodies } = await import('./Bodies');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <><Stage /><Bodies /></>, root);
    const open = (path: string, id: string) => store.openTab(path, { id, kind: 'probe', title: id, data: {} });

    store.openWorkspace('/ws/a');
    open('/ws/a', 'a1');
    store.openWorkspace('/ws/b');
    open('/ws/b', 'b1');
    open('/ws/b', 'b2');
    open('/ws/b', 'b3');
    await flush();
    expect(mounts.sort()).toEqual(['a1', 'b1', 'b2', 'b3']);

    store.closeWorkspace('/ws/a');
    await flush();
    expect(cleanups).toEqual(['a1']);

    const g = store.state.workspaces[0].focusGroupId;
    store.splitGroup(g, 'row', 'b2');
    await flush();
    store.splitGroup(store.state.workspaces[0].focusGroupId, 'column', 'b2');
    await flush();
    store.moveTab('b3', store.state.workspaces[0].focusGroupId, 0);
    await flush();
    store.dropTab('b1', store.state.workspaces[0].focusGroupId, 'right');
    await flush();

    expect(cleanups).toEqual(['a1']);
    expect(mounts.sort()).toEqual(['a1', 'b1', 'b2', 'b3']);
    dispose();
  });
});

describe('body order', () => {
  // 잡는 결함: 몸체 DOM이 탭·워크스페이스 순서를 따라가서, 탭 순서만 바꿔도 몸체 노드가 다시 끼워진다(iframe이 다시 로드되고
  // xterm 캔버스가 비워진다).
  it('keeps body nodes in place when tabs or workspaces are reordered', async () => {
    vi.resetModules();
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { Stage } = await import('./Stage');
    const { Bodies } = await import('./Bodies');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <><Stage /><Bodies /></>, root);
    const open = (path: string, id: string) => store.openTab(path, { id, kind: 'none', title: id, data: {} });
    store.openWorkspace('/ws/a');
    open('/ws/a', 'x');
    open('/ws/a', 'y');
    open('/ws/a', 'z');
    store.openWorkspace('/ws/b');
    open('/ws/b', 'w');
    store.openWorkspace('/ws/c');
    await flush();
    const layer = root.querySelector('.bodies')!;
    const records: MutationRecord[] = [];
    const watch = new MutationObserver((r) => records.push(...r));
    watch.observe(layer, { childList: true });

    store.moveTab('z', store.state.workspaces[0].focusGroupId, 0);
    store.dropTab('x', store.state.workspaces[0].focusGroupId, 'right');
    store.setSideBySide(['/ws/a', '/ws/c']);
    await flush();

    records.push(...watch.takeRecords());
    expect(records.filter((r) => r.addedNodes.length > 0 || r.removedNodes.length > 0)).toEqual([]);
    dispose();
  });
});

describe('tab heads', () => {
  // 잡는 결함: 탭 머리에 키보드로 닿거나 옆 탭으로 옮겨 갈 수 없다.
  it('moves to the next tab with the arrow key', async () => {
    vi.resetModules();
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { Stage } = await import('./Stage');
    const { Bodies } = await import('./Bodies');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <><Stage /><Bodies /></>, root);
    store.openWorkspace('/ws/k');
    store.openTab('/ws/k', { id: 'k1', kind: 'none', title: 'k1', data: {} });
    store.openTab('/ws/k', { id: 'k2', kind: 'none', title: 'k2', data: {} });
    store.focusTab('k1');
    await flush();
    const head = root.querySelector<HTMLElement>('.tab[data-tab="k1"]')!;
    expect(head.tabIndex).toBe(0);
    head.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    await flush();
    expect(store.state.workspaces[0].groups[store.state.workspaces[0].focusGroupId].activeTabId).toBe('k2');
    expect((document.activeElement as HTMLElement).dataset.tab).toBe('k2');
    dispose();
  });
});

describe('dragging', () => {
  // 잡는 결함: 끄는 중에 창이 초점을 잃거나 포인터가 취소되면 구독이 남아, 놓은 뒤에도 마우스를 움직이면 폭·비율이 바뀐다.
  it('stops on cancel and on window blur', async () => {
    const { dragWithPointer } = await import('./drag');
    for (const end of ['pointercancel', 'blur'] as const) {
      const el = document.createElement('div');
      document.body.appendChild(el);
      const moves: number[] = [];
      const down = new MouseEvent('pointerdown', { cancelable: true }) as PointerEvent;
      Object.defineProperty(down, 'currentTarget', { value: el });
      Object.defineProperty(down, 'pointerId', { value: 1 });
      dragWithPointer(down, (e) => moves.push(e.clientX));
      el.dispatchEvent(new MouseEvent('pointermove', { clientX: 5 }));
      (end === 'blur' ? window : el).dispatchEvent(new Event(end));
      el.dispatchEvent(new MouseEvent('pointermove', { clientX: 9 }));
      expect(moves).toEqual([5]);
      el.remove();
    }
  });
});

describe('workspace tabs', () => {
  // 잡는 결함: 키보드로 워크스페이스 탭의 메뉴에서 나란히 보기를 고르면 묶음이 바뀌며 탭 요소가 새로 만들어져 초점이 사라진다.
  it('keeps keyboard focus on the focused workspace tab after the pair changes', async () => {
    vi.resetModules();
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { TabBar } = await import('./TabBar');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <TabBar />, root);
    store.openWorkspace('/ws/a');
    store.openWorkspace('/ws/b');
    store.openWorkspace('/ws/c');
    store.focusWorkspace('/ws/a');
    await flush();
    root.querySelector<HTMLElement>('.wtab[data-path="/ws/a"]')!.focus();
    store.setSideBySide(['/ws/a', '/ws/c']);
    await flush();
    expect((document.activeElement as HTMLElement).dataset.path).toBe('/ws/a');
    dispose();
  });
});

describe('side by side cards', () => {
  // 잡는 결함: 셋 이상 나란히 띄우면 가름선이 하나만 그려지거나, 카드와 가름선의 자리(order)가 어긋나 카드끼리 붙거나 순서가 바뀐다.
  it('puts a divider between every two cards, in group order', async () => {
    vi.resetModules();
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { Stage } = await import('./Stage');
    const { Bodies } = await import('./Bodies');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <><Stage /><Bodies /></>, root);
    for (const p of ['/ws/a', '/ws/b', '/ws/c']) store.openWorkspace(p);
    store.setSideBySide(['/ws/c', '/ws/a', '/ws/b']);
    await flush();
    const order = (el: Element) => Number((el as HTMLElement).style.order);
    const cards = [...root.querySelectorAll('[data-probe="shell.card"]:not([hidden])')];
    expect(cards.map((c) => [(c as HTMLElement).dataset.workspace, order(c)]).sort((x, y) => (x[1] as number) - (y[1] as number))).toEqual([
      ['/ws/c', 1],
      ['/ws/a', 3],
      ['/ws/b', 5],
    ]);
    expect([...root.querySelectorAll('[data-probe="shell.stage.divider"]')].map(order)).toEqual([2, 4]);
    dispose();
  });
});

describe('drop beside a group', () => {
  // 잡는 결함: 칸의 왼쪽 · 위쪽 끝에 놓으면 새 칸이 생기지 않고 그 칸의 탭으로 들어가거나, 오른쪽 · 아래쪽에 생긴다.
  // 기대값 출처: spec/02 6.1절(칸의 네 쪽 30%).
  it.each([
    { x: 10, y: 50, dir: 'row' },
    { x: 50, y: 10, dir: 'column' },
  ])('puts the new group first at ($x, $y)', async ({ x, y, dir }) => {
    vi.resetModules();
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { Stage, fileDropTarget } = await import('./Stage');
    const { Bodies } = await import('./Bodies');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <><Stage /><Bodies /></>, root);
    store.openWorkspace('/ws/a');
    for (const id of ['x', 'y']) store.openTab('/ws/a', { id, kind: 'none', title: id, data: {} });
    await flush();
    root.querySelector('.group .views')!.getBoundingClientRect = () => new DOMRect(0, 0, 100, 100);
    root.querySelector('.group .tabbar')!.getBoundingClientRect = () => new DOMRect(0, -20, 100, 10);
    const old = store.state.workspaces[0].focusGroupId;

    const t = fileDropTarget(window, x, y)!;
    store.dropTab('y', t.gid, t.zone);

    const w = store.state.workspaces[0];
    const added = w.focusGroupId;
    expect(w.groups[added].tabs.map((tab) => tab.id)).toEqual(['y']);
    expect(w.layout).toEqual({ dir, children: [{ group: added }, { group: old }], sizes: [0.5, 0.5] });
    dispose();
  });
});

describe('the + of a locked group', () => {
  // 잡는 결함: 잠근 칸의 '+'에서 고른 탭이 누른 칸이 아니라 다른 칸에 열린다(spec/02 6.1절 '그 칸의 +는 잠긴 칸에서도 그대로').
  // 명령이 칸을 넘기지 않아도 타입 검사는 잡지 못한다.
  it.each(['terminal', 'browser.open', 'mobile.open', 'monitor.open'])('opens %s in that group', async (picked) => {
    vi.resetModules();
    vi.doMock('../overlays', async (real) => ({ ...(await real<typeof import('../overlays')>()), openMenu: async () => picked }));
    vi.doMock('../screens/new-session/catalog', () => ({ catalog: () => ({ install: { claude: true } }), isMissing: () => false, refreshInstall: async () => {} }));
    const store = await import('../state/store');
    await import('../tabs/browser/commands');
    await import('../tabs/mobile/commands');
    await import('../tabs/monitor/commands');
    const { render } = await import('solid-js/web');
    const { Stage } = await import('./Stage');
    const { Bodies } = await import('./Bodies');
    // 터미널 몸체는 xterm을 띄우므로 빈 것으로 바꾼다.
    const { registerTabKind } = await import('../tabs/registry');
    registerTabKind({ id: 'terminal', icon: 'file', title: (tab) => tab.title, Body: () => null, serialize: (d) => d, restore: () => null });
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <><Stage /><Bodies /></>, root);
    store.openWorkspace('/ws/p');
    store.openTab('/ws/p', { id: 'f', kind: 'none', title: 'f', data: {} });
    await flush();
    root.querySelector<HTMLElement>('[data-probe="card.tabs.lock"]')!.click();
    root.querySelector<HTMLElement>('[data-probe="card.tabs.add"]')!.click();
    await flush();

    const groups = Object.values(store.state.workspaces[0].groups);
    expect(groups.map((g) => [g.locked, g.tabs.length])).toEqual([[true, 2]]);
    dispose();
    vi.doUnmock('../overlays');
    vi.doUnmock('../screens/new-session/catalog');
  });
});
