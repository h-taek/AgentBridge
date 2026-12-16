// 탭 몸체의 수명(spec/02 2.1절: 세션을 전환해도 다른 탭의 프로세스는 유지된다). 세션 탭 몸체는 onCleanup에서 detach하므로,
// 다른 워크스페이스를 닫거나 그룹을 나누거나 탭을 옮겨도 남은 탭의 몸체가 다시 마운트되면 안 된다.
import { describe, expect, it, vi } from 'vitest';

vi.mock('../core/client', () => ({
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
  request: vi.fn(async () => []),
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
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
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <Stage />, root);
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

describe('tab heads', () => {
  // 잡는 결함: 탭 머리에 키보드로 닿거나 옆 탭으로 옮겨 갈 수 없다.
  it('moves to the next tab with the arrow key', async () => {
    vi.resetModules();
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { Stage } = await import('./Stage');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <Stage />, root);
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
