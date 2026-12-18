// 왼쪽 패널 세션 목록. core 연결·오버레이·앱 저장소는 가짜다.
import { describe, expect, it, vi } from 'vitest';
import type { SessionListItem } from '@agentbridge/ui/protocol';

let list: SessionListItem[] = [];
vi.mock('../core/client', () => ({
  conn: () => ({ epoch: 1, state: 'ready' }),
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
  request: vi.fn(async (m: string) => (m === 'session.list' ? list : m === 'usage.get' ? { snapshots: [] } : null)),
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
}));
vi.mock('../app_store/api', () => ({
  readAppSettings: async () => ({ confirmClose: false }),
  readWindowState: async () => null,
  writeWindowState: async () => {},
}));
vi.mock('../overlays', () => ({
  openMenu: vi.fn(async () => 'rename'),
  openPopover: () => () => {},
  confirm: vi.fn(async () => null),
  toast: vi.fn(async () => null),
}));

const flush = () => new Promise((r) => setTimeout(r, 0));

const item = (n: number, activity: SessionListItem['activity'] = 'idle', lastChattedAt?: string): SessionListItem => ({
  sessionId: `s${n}`,
  model: 'claude',
  modelSessionId: null,
  createdAt: `2026-12-${String(10 + n).padStart(2, '0')}T00:00:00Z`,
  closedAt: null,
  running: true,
  activity,
  cwd: '/ws',
  viewers: 0,
  ...(lastChattedAt ? { lastChattedAt } : {}),
});

describe('session list', () => {
  // 잡는 결함: 이름을 고치는 중에 목록이 새로 오면(sessions.changed — 다른 세션의 상태 변화만으로도 온다) 줄이 다시 그려져
  // 입력 칸과 쓰던 글이 사라진다.
  it('keeps the rename input and its text when the list refreshes', async () => {
    vi.resetModules();
    list = [item(1), item(2)];
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { LeftPanel } = await import('./LeftPanel');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <LeftPanel />, root);
    store.openWorkspace('/ws');
    await flush();
    await flush();
    const row = root.querySelector<HTMLElement>('[data-session="s1"]')!;
    row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    await flush();
    const input = root.querySelector<HTMLInputElement>('input.rename')!;
    input.value = 'new name';
    input.dispatchEvent(new InputEvent('input', { bubbles: true }));

    list = [item(1), item(2, 'running')];
    await store.refreshSessions('/ws');
    await flush();

    const after = root.querySelector<HTMLInputElement>('[data-session="s1"] input.rename');
    expect(after).not.toBeNull();
    expect(after!.value).toBe('new name');
    dispose();
  });

  // 잡는 결함: 이름을 고치는 줄이 목록 갱신으로 다른 자리로 옮겨 가거나 6개 제한 밖으로 밀려 사라져, 입력과 초점을 잃는다.
  // 세션 둘이 위로 올라오면 앞줄이 빠져 입력 줄이 당겨지고 새 줄이 '더 보기' 아래에 붙는다. 편집이 끝나면 최신 목록이 아니다.
  it('freezes the visible rows while a row is renamed and shows the latest list after', async () => {
    vi.resetModules();
    list = Array.from({ length: 7 }, (_, i) => item(i + 1));
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { LeftPanel } = await import('./LeftPanel');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <LeftPanel />, root);
    store.openWorkspace('/ws');
    await flush();
    await flush();
    const order = () =>
      [...root.querySelectorAll<HTMLElement>('.list .row')].map((r) => r.dataset.session ?? (r.classList.contains('morer') ? 'more' : '?'));
    // 맨 아래(여섯째) 줄 s2를 고친다. 최근 대화 순이라 s7..s2가 보인다.
    const shown = ['s7', 's6', 's5', 's4', 's3', 's2', 'more'];
    expect(order()).toEqual(shown);
    root.querySelector<HTMLElement>('[data-session="s2"]')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    await flush();
    await flush();
    const input = root.querySelector<HTMLInputElement>('[data-session="s2"] input.rename')!;
    expect(document.activeElement).toBe(input);

    // s1과 새 세션 s8이 방금 대화해 맨 위로 온다. 최신 목록의 여섯 줄은 s8 s1 s7 s6 s5 s4다.
    list = [...Array.from({ length: 7 }, (_, i) => item(i + 1)).slice(1), item(1, 'idle', '2026-12-30T00:00:00Z'), item(8, 'idle', '2026-12-31T00:00:00Z')];
    await store.refreshSessions('/ws');
    await flush();

    expect(order()).toEqual(shown);
    expect(root.querySelector('[data-session="s2"] input.rename')).toBe(input);
    expect(document.activeElement).toBe(input);

    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await flush();
    expect(order()).toEqual(['s8', 's1', 's7', 's6', 's5', 's4', 'more']);
    dispose();
  });

  // 잡는 결함: 세션 줄에 키보드로 닿거나 열 수 없다(Tab 순서에 없고 Enter가 아무 일도 안 한다). ↓로 다음 줄로 가지 않는다.
  it('opens a session with Enter and moves between rows with the arrow keys', async () => {
    vi.resetModules();
    list = [item(1), item(2)];
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { LeftPanel } = await import('./LeftPanel');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <LeftPanel />, root);
    store.openWorkspace('/ws');
    await flush();
    await flush();
    const first = root.querySelector<HTMLElement>('[data-probe="shell.left.session"]')!;
    expect(first.tabIndex).toBe(0);
    first.focus();
    first.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    const second = document.activeElement as HTMLElement;
    expect(second.dataset.session).not.toBe(first.dataset.session);
    second.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await flush();
    expect(store.findSessionTab(second.dataset.session!)).not.toBeNull();
    dispose();
  });

  // 잡는 결함: 탭바가 없는 화면(새 세션 등)에서 워크스페이스로 바로 갈 길이 없다. 이름을 눌러도 목록만 접히거나, 꺾쇠를 눌러도
  // 워크스페이스 화면으로 넘어간다(Finder: 꺾쇠는 접고 펴기, 이름은 열기).
  it('opens the workspace from its name and folds it from the chevron', async () => {
    vi.resetModules();
    list = [item(1)];
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { LeftPanel } = await import('./LeftPanel');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <LeftPanel />, root);
    store.openWorkspace('/ws');
    store.openNewSession();
    await flush();
    await flush();
    const head = () => root.querySelector<HTMLElement>('[data-probe="shell.left.ws-head"]')!;
    const rows = () => root.querySelectorAll('[data-probe="shell.left.session"]').length;
    expect(store.state.center).toBe('new-session');
    expect(rows()).toBe(1);

    root.querySelector<HTMLElement>('[data-probe="shell.left.ws-toggle"]')!.click();
    await flush();
    expect(rows()).toBe(0);
    expect(store.state.center).toBe('new-session');

    head().querySelector<HTMLElement>('.name')!.click();
    await flush();
    expect(store.state.center).toBe('tabs');
    expect(store.state.focusPath).toBe('/ws');
    expect(rows()).toBe(0);
    dispose();
  });

  // 잡는 결함: 왼쪽 패널 오른쪽 가장자리를 끌어도 폭이 바뀌지 않는다(폭이 CSS에 고정).
  it('resizes from its right edge', async () => {
    vi.resetModules();
    Object.defineProperty(window, 'innerWidth', { value: 1400, configurable: true });
    list = [];
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { LeftPanel } = await import('./LeftPanel');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <LeftPanel />, root);
    const handle = root.querySelector<HTMLElement>('.side .resize');
    expect(handle).not.toBeNull();
    handle!.dispatchEvent(new MouseEvent('pointerdown', { clientX: 264, bubbles: true, cancelable: true }));
    handle!.dispatchEvent(new MouseEvent('pointermove', { clientX: 330 }));
    expect(store.state.left.width).toBe(330);
    expect(root.querySelector<HTMLElement>('.side')!.style.width).toBe('330px');
    handle!.dispatchEvent(new MouseEvent('pointermove', { clientX: 900 }));
    expect(store.state.left.width).toBe(480);
    handle!.dispatchEvent(new MouseEvent('pointerup'));

    // 창이 1100px이고 오른쪽이 300이면 왼쪽은 400까지만 넓어진다(가운데 최소 400). 줄이는 것은 지금 끄는 왼쪽이다.
    store.setRightPanel({ open: true, width: 300 });
    store.setLeft({ width: 264 });
    Object.defineProperty(window, 'innerWidth', { value: 1100, configurable: true });
    handle!.dispatchEvent(new MouseEvent('pointerdown', { clientX: 264, bubbles: true, cancelable: true }));
    handle!.dispatchEvent(new MouseEvent('pointermove', { clientX: 900 }));
    expect([store.state.left.width, store.state.rightPanel.width]).toEqual([400, 300]);
    handle!.dispatchEvent(new MouseEvent('pointerup'));
    Object.defineProperty(window, 'innerWidth', { value: 1024, configurable: true });
    dispose();
  });
});
