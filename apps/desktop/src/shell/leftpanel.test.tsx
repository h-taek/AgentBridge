// 왼쪽 패널 세션 목록. core 연결·오버레이·앱 저장소는 가짜다.
import { describe, expect, it, vi } from 'vitest';
import type { SessionListItem } from '@ergane/ui/protocol';

let list: SessionListItem[] = [];
vi.mock('../core/client', () => ({
  conn: () => ({ epoch: 1, state: 'ready', scratchpadPath: '/sp' }),
  connOf: () => ({ epoch: 1, state: 'ready', scratchpadPath: '/sp' }),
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

  // 잡는 결함: 프로젝트 우클릭의 '이름 바꾸기'가 입력 칸을 열지 않거나, 고친 이름이 그 프로젝트의 제목으로 저장되지 않는다.
  it('renames a project from its head menu', async () => {
    vi.resetModules();
    list = [item(1)];
    const store = await import('../state/store');
    const { request } = await import('../core/client');
    const { render } = await import('solid-js/web');
    const { LeftPanel } = await import('./LeftPanel');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <LeftPanel />, root);
    store.openWorkspace('/ws');
    await flush();
    await flush();
    root.querySelector('[data-probe="shell.left.ws-head"]')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    await flush();
    const input = root.querySelector<HTMLInputElement>('[data-probe="shell.left.ws-head"] input.rename')!;
    input.value = '새 제목';
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await flush();
    expect(request).toHaveBeenCalledWith('workspace.rename', { workspaceId: 'id:/ws', title: '새 제목' });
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

  // 잡는 결함: 탭바가 없는 화면(새 세션 등)에서 워크스페이스로 바로 갈 길이 없거나, 접으려고 머리를 눌렀는데 워크스페이스
  // 화면으로 넘어간다(머리는 접고 펴기, 바로가기 단추는 열기).
  it('folds the project from its head and opens it, unfolded, only from the shortcut button', async () => {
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

    head().querySelector<HTMLElement>('.name')!.click();
    await flush();
    expect(rows()).toBe(0);
    expect(store.state.center).toBe('new-session');

    root.querySelector<HTMLElement>('[data-probe="shell.left.ws-open"]')!.click();
    await flush();
    expect(store.state.center).toBe('tabs');
    expect(store.state.focusPath).toBe('/ws');
    expect(rows()).toBe(1);
    dispose();
  });

  // 잡는 결함: 서브 목록의 '더 보기'가 아무것도 열지 않는다. 보고 있는 탭의 서브가 확인 표시가 지워지는 순간 목록에서 사라진다.
  // 접었다 펴도 펼친 수가 남는다.
  it('opens more subs, keeps the viewed one, and starts over after folding them', async () => {
    vi.resetModules();
    const sub = (n: number, activity: SessionListItem['activity'] = 'idle') => ({ ...item(n, activity), parentSessionId: 's1' });
    list = [item(1), sub(2, 'done'), ...Array.from({ length: 8 }, (_, i) => sub(i + 3))];
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { LeftPanel } = await import('./LeftPanel');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <LeftPanel />, root);
    store.openWorkspace('/ws');
    await flush();
    await flush();
    const subs = () => [...root.querySelectorAll<HTMLElement>('.row.child[data-session]')].map((r) => r.dataset.session);
    const count = () => root.querySelector<HTMLElement>('[data-probe="shell.left.subcount"]')!;
    const more = () => root.querySelector<HTMLElement>('[data-probe="shell.left.more-subs"]');
    const first = ['s10', 's9', 's8', 's7', 's6', 's5', 's2'];
    count().click();
    await flush();
    expect(subs()).toEqual(first);

    root.querySelector<HTMLElement>('[data-session="s2"]')!.click();
    await flush();
    list = [item(1), ...Array.from({ length: 9 }, (_, i) => sub(i + 2))];
    await store.refreshSessions('/ws');
    await flush();
    expect(subs()).toEqual(first);
    expect(root.querySelector('[data-session="s2"]')!.classList.contains('sel')).toBe(true);

    more()!.click();
    await flush();
    expect(subs()).toHaveLength(9);
    expect(more()).toBeNull();
    count().click();
    await flush();
    count().click();
    await flush();
    expect(subs()).toEqual(first);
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

describe('project list', () => {
  // 잡는 결함: 저장소의 프로젝트가 많을 때 목록이 끝없이 길어지거나, '더 보기'가 남은 것을 한꺼번에 다 열거나 아무것도 열지 않는다.
  it('shows the first five projects and ten more per press, and keeps each fold across reopening', async () => {
    vi.resetModules();
    list = [];
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { LeftPanel } = await import('./LeftPanel');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <LeftPanel />, root);
    for (let i = 0; i < 17; i++) store.openWorkspace(`/p${i}`);
    await flush();
    const heads = () => root.querySelectorAll('[data-probe="shell.left.ws-head"]').length;
    const more = () => root.querySelector<HTMLElement>('[data-probe="shell.left.more-projects"]');
    expect(heads()).toBe(5);
    more()!.click();
    await flush();
    expect(heads()).toBe(15);
    more()!.click();
    await flush();
    expect(heads()).toBe(17);
    expect(more()).toBeNull();

    // 잡는 결함: '프로젝트' 묶음을 닫았다 열면 접어 둔 프로젝트가 다시 펼쳐지거나, '더 보기'로 펼친 프로젝트가 그대로 남는다.
    root.querySelector<HTMLElement>('[data-probe="shell.left.ws-head"]')!.click();
    expect(store.state.left.folded).toHaveLength(1);
    const group = root.querySelector<HTMLElement>('[data-probe="shell.left.projects-toggle"]')!;
    group.click();
    await flush();
    group.click();
    await flush();
    expect(heads()).toBe(5);
    expect(root.querySelector('[data-probe="shell.left.ws-head"]')!.getAttribute('aria-expanded')).toBe('false');
    dispose();
  });
});

describe('no-folder workspace', () => {
  // 잡는 결함: '폴더 없음' 워크스페이스(scratchpad)가 '프로젝트' 목록에 뜨거나, 목록에서 거르면서 '최근' 묶음에서도 사라진다
  // (spec/02 2.9절). '최근' 줄의 워크스페이스 이름은 폴더 이름(sp)이 아니라 '폴더 없음'이다. '최근'에만 보이는 그 세션을
  // 지울 길이 없다(우클릭 메뉴가 '프로젝트' 목록 줄에만 있다).
  it('keeps it out of the project list but in the recent group under the no-folder name, where its session can be deleted', async () => {
    vi.resetModules();
    list = [item(1)];
    const overlays = await import('../overlays');
    const client = await import('../core/client');
    const store = await import('../state/store');
    const { t } = await import('../i18n');
    const { render } = await import('solid-js/web');
    const { LeftPanel } = await import('./LeftPanel');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <LeftPanel />, root);
    store.openWorkspace('/ws');
    store.openWorkspace('/sp');
    await flush();
    await flush();
    expect(root.querySelectorAll('[data-probe="shell.left.ws-head"]')).toHaveLength(1);
    root.querySelector<HTMLElement>('[data-probe="shell.left.recent-toggle"]')!.click();
    await flush();
    const titles = [...root.querySelectorAll('[data-probe="shell.left.recent"]')].map((r) => r.getAttribute('title'));
    expect(titles).toContain(t('shell.noFolder'));

    vi.mocked(overlays.openMenu).mockResolvedValueOnce('delete');
    vi.mocked(overlays.confirm).mockResolvedValueOnce('delete');
    const noFolderRow = [...root.querySelectorAll<HTMLElement>('[data-probe="shell.left.recent"]')].find(
      (r) => r.getAttribute('title') === t('shell.noFolder'),
    )!;
    noFolderRow.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    await flush();
    await flush();
    expect(vi.mocked(client.request).mock.calls.filter(([m]) => m === 'session.delete')).toEqual([['session.delete', { sessionId: 's1' }]]);
    dispose();
  });
});

describe('project delete', () => {
  // 잡는 결함: 프로젝트 삭제가 확인 없이 지우거나, core 삭제(workspace.delete)가 실패했는데 목록에서 빠져 데이터가 남은 채
  // 사라져 보이거나, 성공했는데 목록에 남는다. 확인 창이 다른 화면에서 작업 중인 세션을 보이지 않는다. 지우지 못했는데 이
  // 화면의 탭을 닫아 버린다.
  it('asks first, deletes through the core, and drops the project from the list only after it succeeded', async () => {
    vi.resetModules();
    // 이 앱에 탭이 없는(다른 화면에서 도는) 작업 중 세션.
    list = [item(1, 'running')];
    const overlays = await import('../overlays');
    const client = await import('../core/client');
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { LeftPanel } = await import('./LeftPanel');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <LeftPanel />, root);
    store.openWorkspace('/ws');
    await flush();
    await flush();
    const req = vi.mocked(client.request);
    const deletes = () => req.mock.calls.filter(([m]) => m === 'workspace.delete');
    const rightClick = async () => {
      vi.mocked(overlays.openMenu).mockResolvedValueOnce('delete');
      root.querySelector('[data-probe="shell.left.ws-head"]')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true }));
      await flush();
      await flush();
    };

    const confirm = vi.mocked(overlays.confirm);
    confirm.mockResolvedValueOnce('cancel');
    await rightClick();
    expect(confirm.mock.calls.at(-1)![0].list).toEqual([expect.anything(), expect.objectContaining({ harness: 'claude' })]);
    expect(deletes()).toHaveLength(0);
    expect(store.state.listed).toEqual(['/ws']);

    vi.mocked(overlays.confirm).mockResolvedValueOnce('delete');
    const answer = req.getMockImplementation()!;
    req.mockImplementation(async (m, ...rest) => {
      if (m === 'workspace.delete') throw new Error('busy');
      return answer(m, ...rest);
    });
    await rightClick();
    expect(deletes()).toEqual([['workspace.delete', { workspaceId: 'id:/ws' }]]);
    expect(store.state.listed).toEqual(['/ws']);
    expect(store.state.workspaces.map((w) => w.path)).toEqual(['/ws']);
    expect(overlays.toast).toHaveBeenCalled();
    req.mockImplementation(answer);

    vi.mocked(overlays.confirm).mockResolvedValueOnce('delete');
    await rightClick();
    expect(deletes()).toHaveLength(2);
    expect(store.state.listed).toEqual([]);
    dispose();
  });
});

describe('project order', () => {
  // 잡는 결함: 방금 연 프로젝트가 저장소에서 받아 붙인 오래된 프로젝트들 뒤(‘더 보기’ 너머)로 밀리거나, 대화가 이어지는 프로젝트가
  // 오래전에 한 번 연 프로젝트보다 아래에 있다.
  it('orders projects by the later of when they were opened and their latest session', async () => {
    const { byRecentUse } = await import('./sessionRows');
    const e = (at: string) => ({ sessionId: at, harness: 'claude', name: at, lastActiveAt: at, open: true, activity: 'idle' }) as const;
    const sessions: Record<string, ReturnType<typeof e>[]> = { '/old': [e('2026-12-10T00:00:00Z')], '/busy': [e('2026-12-18T05:00:00Z')] };
    const order = byRecentUse(
      ['/old', '/none', '/busy', '/new', '/never'],
      { '/old': '2026-12-01T00:00:00Z', '/busy': '2026-12-02T00:00:00Z', '/new': '2026-12-18T09:00:00Z' },
      (p) => sessions[p] ?? [],
    );
    expect(order).toEqual(['/new', '/busy', '/old', '/none', '/never']);
  });
});

describe('recent sessions', () => {
  // 잡는 결함: '최근' 묶음이 워크스페이스마다 따로 정렬되거나 서브가 끼어, 가장 최근에 쓴 세션이 맨 위에 오지 않는다.
  it('lists main sessions of every workspace by latest activity, without subs', async () => {
    const { recentSessions } = await import('./sessionRows');
    const e = (id: string, at: string, parent?: string) =>
      ({ sessionId: id, harness: 'claude', name: id, lastActiveAt: at, open: true, activity: 'idle', parentSessionId: parent }) as const;
    const r = recentSessions([
      { path: '/a', entries: [e('a1', '2026-12-18T01:00:00Z'), e('a2', '2026-12-18T05:00:00Z', 'a1')] },
      { path: '/b', entries: [e('b1', '2026-12-18T03:00:00Z'), e('b2', '2026-12-18T02:00:00Z', 'gone')] },
    ]);
    expect(r.map((x) => [x.path, x.entry.sessionId])).toEqual([
      ['/b', 'b1'],
      ['/b', 'b2'],
      ['/a', 'a1'],
    ]);
  });

  // 잡는 결함: '최근' 묶음이 처음 수에서 잘려 그 뒤 세션을 볼 길이 없거나, '더 보기'가 남은 것을 한꺼번에 다 열거나 아무것도 열지 않거나,
  // 접었다 펴도 펼친 수가 그대로 남는다.
  it('shows the first eight and ten more per press, and starts over after reopening', async () => {
    vi.resetModules();
    list = Array.from({ length: 19 }, (_, i) => item(i + 1));
    const store = await import('../state/store');
    const { render } = await import('solid-js/web');
    const { LeftPanel } = await import('./LeftPanel');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = render(() => <LeftPanel />, root);
    store.openWorkspace('/ws');
    await flush();
    await flush();
    const group = root.querySelector<HTMLElement>('[data-probe="shell.left.recent-toggle"]')!;
    group.click();
    await flush();
    const rows = () => root.querySelectorAll('[data-probe="shell.left.recent"]').length;
    const more = () => root.querySelector<HTMLElement>('[data-probe="shell.left.more-recent"]');
    expect(rows()).toBe(8);
    expect(more()).not.toBeNull();
    more()!.click();
    await flush();
    expect(rows()).toBe(18);
    more()!.click();
    await flush();
    expect(rows()).toBe(19);
    expect(more()).toBeNull();
    group.click();
    await flush();
    group.click();
    await flush();
    expect(rows()).toBe(8);
    dispose();
  });
});
