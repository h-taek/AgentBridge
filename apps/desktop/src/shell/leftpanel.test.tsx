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
  it('keeps the row being renamed in place and focused while the list reorders', async () => {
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
    const order = () => [...root.querySelectorAll<HTMLElement>('[data-probe="shell.left.session"]')].map((r) => r.dataset.session);
    // 맨 아래(여섯째) 줄 s2를 고친다. 최근 대화 순이라 s7..s2가 보인다.
    expect(order()).toEqual(['s7', 's6', 's5', 's4', 's3', 's2']);
    root.querySelector<HTMLElement>('[data-session="s2"]')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    await flush();
    await flush();
    const input = root.querySelector<HTMLInputElement>('[data-session="s2"] input.rename')!;
    expect(document.activeElement).toBe(input);

    // s1이 방금 대화해 맨 위로 오면 s2는 일곱째가 되어 6개 밖으로 밀린다.
    list = [...Array.from({ length: 7 }, (_, i) => item(i + 1)).slice(1), item(1, 'idle', '2026-12-31T00:00:00Z')];
    await store.refreshSessions('/ws');
    await flush();

    expect(order().indexOf('s2')).toBe(5);
    expect(root.querySelector('[data-session="s2"] input.rename')).toBe(input);
    expect(document.activeElement).toBe(input);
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

  // 잡는 결함: 왼쪽 패널 오른쪽 가장자리를 끌어도 폭이 바뀌지 않는다(폭이 CSS에 고정).
  it('resizes from its right edge', async () => {
    vi.resetModules();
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
    dispose();
  });
});
