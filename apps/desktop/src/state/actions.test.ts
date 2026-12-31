// 앱 상태 규칙(계획 3.4절·8절 state 줄). 기대값은 계획 3.4절과 spec/02 6.1·6.2절의 문장이다.
import { describe, expect, it } from 'vitest';
import type { SessionListItem } from '@ergane/ui/protocol';
import { registerTabKind } from '../tabs/registry';
import * as A from './actions';
import { initialState, type AppState, type Tab } from './model';

// 세션 탭 종류(D3가 만든다)의 가짜. data는 { sessionId }이고, 지워진 세션 표시('gone')는 되살리지 못한다.
registerTabKind<{ sessionId: string }>({
  id: 'session',
  icon: 'file',
  title: (tab) => tab.title,
  Body: () => null,
  serialize: (d) => d,
  restore: (j) => {
    const sessionId = (j as { sessionId?: unknown } | null)?.sessionId;
    return typeof sessionId === 'string' && sessionId !== 'gone' ? { sessionId } : null;
  },
});

const item = (sessionId: string, extra: Partial<SessionListItem> = {}): SessionListItem => ({
  sessionId,
  model: 'claude',
  modelSessionId: null,
  createdAt: '2026-12-01T00:00:00Z',
  closedAt: null,
  running: true,
  activity: 'idle',
  cwd: '/ws/a',
  viewers: 0,
  ...extra,
});

const tab = (id: string, kind = 'placeholder', data: unknown = {}): Tab => ({ id, kind, title: id, data });

function focusedTabId(s: AppState): string | null {
  const w = A.findWorkspace(s, s.focusPath)!;
  return w.groups[w.focusGroupId].activeTabId;
}

describe('session tabs are one per session', () => {
  // 잡는 결함: 같은 세션을 다시 열면 탭이 하나 더 생기거나(같은 PTY를 두 탭이 그린다), core의 session.openTab(focus 거짓)이
  // 사용자가 보던 탭에서 초점을 빼앗는다.
  it('reuses the open tab and moves focus only when asked', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.setSessions(s, '/ws/a', [item('s1'), item('s2')]);
    s = A.openTab(s, '/ws/a', tab('mine'));
    s = A.openSessionTab(s, 's1', { focus: false });
    expect(focusedTabId(s)).toBe('mine');

    s = A.openSessionTab(s, 's1', { focus: false });
    s = A.openTab(s, '/ws/a', { id: 'dup', kind: 'session', title: 'x', data: { sessionId: 's1' } }, { focus: false });
    const tabs = Object.values(A.findWorkspace(s, '/ws/a')!.groups).flatMap((g) => g.tabs);
    expect(tabs.filter((t) => A.sessionIdOf(t) === 's1')).toHaveLength(1);
    expect(focusedTabId(s)).toBe('mine');

    s = A.openSessionTab(s, 's1', { focus: true });
    expect(focusedTabId(s)).toBe(A.findSessionTab(s, 's1')!.tab.id);
  });

  // 잡는 결함: 새 세션 탭이 create 답을 받아 데이터를 { sessionId }로 바꿔도 그 세션이 탭으로 잡히지 않아, 같은 세션의
  // session.reveal·목록 열기가 탭을 하나 더 열거나 저장된 창 상태에 pending이 남는다.
  it('a pending tab that got its session id is the tab of that session', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.startSession(s, '/ws/a', { harness: 'claude', prompt: 'hi' });
    const id = focusedTabId(s)!;
    s = A.openTab(s, '/ws/a', tab('mine'));
    s = A.setTabData(s, id, { sessionId: 's1' });
    s = A.setSessions(s, '/ws/a', [item('s1')]);
    s = A.openSessionTab(s, 's1', { focus: true });
    const tabs = Object.values(A.findWorkspace(s, '/ws/a')!.groups).flatMap((g) => g.tabs);
    expect(tabs.map((t) => t.id)).toEqual([id, 'mine']);
    expect(focusedTabId(s)).toBe(id);
    expect(JSON.stringify(A.serialize(s))).not.toContain('pending');
  });

  // 잡는 결함: beside를 무시해 검색 창의 ⌘↵가 초점 그룹에 열거나, 이미 열린 세션을 옆으로 옮기며 빈 그룹을 만든다.
  it('opens a new session tab beside the focus group and leaves an open one where it is', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.setSessions(s, '/ws/a', [item('s1'), item('s2')]);
    s = A.openTab(s, '/ws/a', tab('mine'));
    s = A.openSessionTab(s, 's1', { focus: true, beside: true });
    const w = A.findWorkspace(s, '/ws/a')!;
    const [first, second] = A.groupOrder(w.layout);
    expect(w.groups[first].tabs.map((t) => t.id)).toEqual(['mine']);
    expect(w.groups[second].tabs.map(A.sessionIdOf)).toEqual(['s1']);
    expect(w.focusGroupId).toBe(second);

    s = A.focusGroup(s, first);
    const again = A.openSessionTab(s, 's1', { focus: true, beside: true });
    const w2 = A.findWorkspace(again, '/ws/a')!;
    expect(A.groupOrder(w2.layout)).toHaveLength(2);
    expect(w2.groups[second].tabs).toHaveLength(1);

    // 옆 칸이 잠겼으면 그 사이에 새 칸을 만든다.
    s = A.setGroupLocked(s, second, true);
    s = A.openFileTab(s, '/ws/a/f', { beside: true });
    const order = A.groupOrder(A.findWorkspace(s, '/ws/a')!.layout);
    expect(order).toEqual([first, A.findWorkspace(s, '/ws/a')!.focusGroupId, second]);
  });

  // 잡는 결함: 이미 있는 탭 id로 다시 열면 같은 id 탭이 하나 더 생긴다(몸체도 둘). 있으면 그 탭으로 초점만(focus 옵션대로).
  it('does not add a second tab with an id that is already open', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openTab(s, '/ws/a', tab('q3'));
    s = A.openTab(s, '/ws/a', tab('other'));
    s = A.openTab(s, '/ws/a', tab('q3'), { focus: false });
    const ids = () => Object.values(A.findWorkspace(s, '/ws/a')!.groups).flatMap((g) => g.tabs.map((t) => t.id));
    expect(ids()).toEqual(['q3', 'other']);
    expect(focusedTabId(s)).toBe('other');
    s = A.openTab(s, '/ws/a', tab('q3'));
    expect(ids()).toEqual(['q3', 'other']);
    expect(focusedTabId(s)).toBe('q3');
  });
});

describe('groups', () => {
  // 잡는 결함: 그룹의 마지막 탭을 닫아도 빈 칸이 남거나, 워크스페이스의 마지막 그룹까지 지워 탭을 열 자리가 없어진다.
  it('merges an emptied group into its neighbour but keeps the last group', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openTab(s, '/ws/a', tab('t1'));
    s = A.openTab(s, '/ws/a', tab('t2'));
    s = A.splitGroup(s, A.findWorkspace(s, '/ws/a')!.focusGroupId, 'row', 't2');
    let w = A.findWorkspace(s, '/ws/a')!;
    expect(A.groupOrder(w.layout)).toHaveLength(2);

    s = A.closeTab(s, 't2');
    w = A.findWorkspace(s, '/ws/a')!;
    expect(A.groupOrder(w.layout)).toEqual([A.findTab(s, 't1')!.groupId]);
    expect(Object.keys(w.groups)).toHaveLength(1);
    expect(w.focusGroupId).toBe(A.findTab(s, 't1')!.groupId);

    s = A.closeTab(s, 't1');
    w = A.findWorkspace(s, '/ws/a')!;
    expect(Object.values(w.groups)).toEqual([{ id: w.focusGroupId, tabs: [], activeTabId: null }]);
    expect(w.layout).toEqual({ group: w.focusGroupId });
  });
});

/** 왼쪽부터의 칸: 탭 id(세션이면 세션 id)와 잠금. */
const panes = (s: AppState, path = '/ws/a') => {
  const w = A.findWorkspace(s, path)!;
  return A.groupOrder(w.layout).map((id) => ({
    tabs: w.groups[id].tabs.map((t) => A.sessionIdOf(t) ?? t.id),
    locked: w.groups[id].locked === true,
  }));
};
const groupOf = (s: AppState, tabId: string) => A.findTab(s, tabId)!.groupId;
const paneOfSession = (s: AppState, sessionId: string) => A.findSessionTab(s, sessionId)!.groupId;

describe('locked groups', () => {
  // 잡는 결함: 잠근 칸에 새 탭이 들어가 보던 것을 가리거나, 최근에 쓴 칸이 아닌 엉뚱한 칸에 열리거나, 열 칸이 없을 때 열리지 않는다.
  it('sends a new tab to the group used last, or to a new one on the right, never into a locked group', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openTab(s, '/ws/a', tab('a'));
    s = A.openTab(s, '/ws/a', tab('b'));
    s = A.splitGroup(s, groupOf(s, 'b'), 'row', 'b');
    s = A.openTab(s, '/ws/a', tab('c'));
    s = A.splitGroup(s, groupOf(s, 'c'), 'row', 'c');
    // [a][b][c] 순서로 만들었고 초점은 c, 그 앞은 b다.
    s = A.setGroupLocked(s, groupOf(s, 'c'), true);
    s = A.openTab(s, '/ws/a', tab('d'));
    expect(groupOf(s, 'd')).toBe(groupOf(s, 'b'));

    s = A.setGroupLocked(s, groupOf(s, 'a'), true);
    s = A.setGroupLocked(s, groupOf(s, 'b'), true);
    s = A.openTab(s, '/ws/a', tab('e'));
    expect(panes(s).map((p) => p.tabs)).toEqual([['a'], ['b', 'd'], ['e'], ['c']]);

    // 이미 열린 탭은 잠긴 칸이어도 그 탭으로 간다.
    s = A.openTab(s, '/ws/a', tab('c'));
    expect(focusedTabId(s)).toBe('c');
    expect(panes(s)).toHaveLength(4);
  });

  // 잡는 결함: 세션 탭이 파일 · 터미널 칸에 섞여 열리거나 칸마다 흩어지고, 잠기지 않아 파일이 세션을 가린다. 마지막 세션을 닫아도
  // 잠금이 남거나, 사용자가 푼 잠금을 다시 건다.
  it('gathers session tabs in one group that locks itself once', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.setSessions(s, '/ws/a', [item('s1'), item('s2'), item('s3'), item('sh', { model: null, kind: 'shell' })]);
    s = A.openSessionTab(s, 'sh', { focus: true });
    const shell = paneOfSession(s, 'sh');
    s = A.openSessionTab(s, 's1', { focus: true });
    expect(panes(s)).toEqual([{ tabs: ['s1'], locked: true }, { tabs: ['sh'], locked: false }]);

    s = A.focusGroup(s, shell);
    s = A.openSessionTab(s, 's2', { focus: true });
    expect(panes(s)[0].tabs).toEqual(['s1', 's2']);

    // 파일이 섞인 칸이 초점이어도 세션 탭만 있는 칸에 연다.
    s = A.moveTab(s, A.findSessionTab(s, 's2')!.tab.id, shell, 1);
    s = A.openSessionTab(s, 's3', { focus: true });
    expect(panes(s)[0].tabs).toEqual(['s1', 's3']);

    // 모두 닫으면 남은 탭의 칸은 잠금이 풀린다.
    const session = paneOfSession(s, 's1');
    s = A.openFileTabIn(s, '/ws/a/f', session, 'center');
    for (const id of ['s1', 's2', 's3']) s = A.closeTab(s, A.findSessionTab(s, id)!.tab.id);
    expect(panes(s).map((p) => p.locked)).toEqual([false, false]);

    // 다시 시작한 칸은 잠그고, 사용자가 풀면 다음 세션이 와도 풀린 채다.
    s = A.openSessionTab(s, 's1', { focus: true });
    s = A.setGroupLocked(s, paneOfSession(s, 's1'), false);
    s = A.openSessionTab(s, 's2', { focus: true });
    expect(panes(s)[0]).toEqual({ tabs: ['s1', 's2'], locked: false });
  });

  // 잡는 결함: 세션이 하나도 없던 빈 워크스페이스의 첫 세션이 빈 칸을 남기고 옆에 열리거나 잠기지 않는다.
  it('uses the only empty group for the first session and locks it', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.startSession(s, '/ws/a', { harness: 'claude', prompt: '' });
    expect(panes(s).map((p) => p.locked)).toEqual([true]);
  });

  // 잡는 결함: 서브의 탭이 부른 세션과 다른 칸에 열리거나, 그 칸에서 보던 탭을 가리거나, 초점을 가져간다.
  it('opens a subagent behind the tabs of the group of its caller', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.setSessions(s, '/ws/a', [item('main'), item('other'), item('sub', { parentSessionId: 'main' })]);
    s = A.openSessionTab(s, 'main', { focus: true });
    s = A.openSessionTab(s, 'other', { focus: true });
    // other를 오른쪽 칸으로 옮긴다. 초점도 그 칸이다.
    s = A.splitGroup(s, paneOfSession(s, 'other'), 'row', A.findSessionTab(s, 'other')!.tab.id);
    const focus = focusedTabId(s);
    s = A.openSessionTab(s, 'sub', { focus: false });
    expect(panes(s).map((p) => p.tabs)).toEqual([['main', 'sub'], ['other']]);
    const caller = A.findWorkspace(s, '/ws/a')!.groups[paneOfSession(s, 'main')];
    expect(A.sessionIdOf(caller.tabs.find((t) => t.id === caller.activeTabId)!)).toBe('main');
    expect(focusedTabId(s)).toBe(focus);
  });

  // 잡는 결함: 에이전트의 `browser open`이 세션 칸에 열리거나, 새 칸을 만들며 사용자의 초점을 옮긴다(spec/02 6.10절).
  it('opens without focus outside the locked session group and leaves focus where it was', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.startSession(s, '/ws/a', { harness: 'claude', prompt: '' }, 'sess');
    s = A.openTab(s, '/ws/a', tab('p1'), { focus: false });
    s = A.openTab(s, '/ws/a', tab('p2'), { focus: false });
    expect(panes(s).map((p) => p.tabs)).toEqual([['sess'], ['p1', 'p2']]);
    expect(focusedTabId(s)).toBe('sess');
    expect(A.findWorkspace(s, '/ws/a')!.groups[groupOf(s, 'p1')].activeTabId).toBe('p1');
  });

  // 잡는 결함: 사용자가 칸을 짚어 연 것(브라우저 탭의 '소스')이 잠겼다는 이유로 다른 칸에 열린다.
  it('opens in the named group even when it is locked', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openTab(s, '/ws/a', tab('page'));
    const here = groupOf(s, 'page');
    s = A.setGroupLocked(s, here, true);
    s = A.openFileTab(s, '/ws/a/f', { groupId: here });
    expect(panes(s)).toHaveLength(1);
  });

  // 잡는 결함: 탭을 모두 닫아 빈 칸 하나만 남았는데 직접 잠근 것이 남아, 다음 파일이 빈 칸 옆에 나뉘어 열린다.
  it('unlocks the only empty group left after the last tab closes', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openTab(s, '/ws/a', tab('a'));
    s = A.setGroupLocked(s, groupOf(s, 'a'), true);
    s = A.closeTab(s, 'a');
    expect(panes(s)).toEqual([{ tabs: [], locked: false }]);

    // 빈 채로 잠근 칸 옆에 연 탭을 닫아 그 빈 칸이 남는다.
    s = A.setGroupLocked(s, A.findWorkspace(s, '/ws/a')!.focusGroupId, true);
    s = A.openTab(s, '/ws/a', tab('b'));
    s = A.closeTab(s, 'b');
    expect(panes(s)).toEqual([{ tabs: [], locked: false }]);
  });
});

describe('side by side', () => {
  // 잡는 결함: 묶음의 카드 하나를 닫거나 빼면 묶음 전체가 풀리거나, 없는 워크스페이스를 가리키거나, 초점이 빠진 카드에 남거나,
  // 카드 수가 바뀌었는데 몫이 옛 카드 수의 것으로 남는다(spec/02 6.1절).
  it('takes out only the closed or removed card, and splits evenly again', () => {
    let s = ['/ws/a', '/ws/b', '/ws/c'].reduce((x, p) => A.openWorkspace(x, p), initialState());
    s = A.setSideBySide(s, ['/ws/a', '/ws/b', '/ws/c']);
    expect(s.splitSizes).toEqual([1 / 3, 1 / 3, 1 / 3]);

    const closed = A.closeWorkspace(s, '/ws/b');
    expect(closed.sideBySide).toEqual(['/ws/a', '/ws/c']);
    expect(closed.splitSizes).toEqual([0.5, 0.5]);

    const removed = A.removeFromSplit(A.focusWorkspace(s, '/ws/b'), '/ws/b');
    expect(removed.sideBySide).toEqual(['/ws/a', '/ws/c']);
    expect(removed.focusPath).toBe('/ws/c');
    expect(A.findWorkspace(removed, '/ws/b')).toBeDefined();

    s = A.closeWorkspace(closed, '/ws/c');
    expect(s.sideBySide).toBeNull();
    expect(A.visibleWorkspaces(s)).toEqual(['/ws/a']);
  });

  // 잡는 결함: 분할 보기로 열면 옆자리가 비지 않고 다음 워크스페이스가 저절로 붙는다(Chrome 분할 보기처럼 비워 두고 다음에 고른 것을 넣는다).
  it('opens a split with an empty side that the next chosen workspace fills', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openWorkspace(s, '/ws/b');
    s = A.openWorkspace(s, '/ws/c');
    s = A.openSplit(s, '/ws/a');
    expect(A.pendingSplitShown(s)).toBe(true);
    expect(A.visibleWorkspaces(s)).toEqual(['/ws/a']);

    s = A.focusWorkspace(s, '/ws/c');
    expect(s.splitPending).toBeNull();
    expect(s.sideBySide).toEqual(['/ws/a', '/ws/c']);
    expect(s.workspaces.map((w) => w.path)).toEqual(['/ws/a', '/ws/c', '/ws/b']);
  });

  // 잡는 결함: 옆자리가 빈 채로 그 워크스페이스를 닫으면 빈 분할이 없는 워크스페이스를 가리킨다.
  it('forgets the empty split when its workspace closes', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openWorkspace(s, '/ws/b');
    s = A.closeWorkspace(A.openSplit(s, '/ws/a'), '/ws/a');
    expect(s.splitPending).toBeNull();
  });

  // 잡는 결함: 워크스페이스 탭을 카드에 놓아도 그 카드 옆에 더해지지 않거나(묶음이면 한쪽을 바꿔치기), 놓은 쪽과 반대 자리에
  // 들어가거나, 이미 보이는 것을 다시 넣는다(spec/02 6.1절).
  it('adds a dropped workspace tab next to the card it was dropped on, on that side', () => {
    let s = ['/ws/a', '/ws/b', '/ws/c', '/ws/d'].reduce((x, p) => A.openWorkspace(x, p), initialState());
    s = A.focusWorkspace(s, '/ws/a');
    expect(A.dropWorkspace(s, '/ws/a', '/ws/a', 'right')).toBe(s);

    const right = A.dropWorkspace(s, '/ws/b', '/ws/a', 'right');
    expect(right.sideBySide).toEqual(['/ws/a', '/ws/b']);
    expect(right.focusPath).toBe('/ws/b');
    expect(A.dropWorkspace(s, '/ws/b', '/ws/a', 'left').sideBySide).toEqual(['/ws/b', '/ws/a']);

    // 묶음의 가운데 카드에 놓으면 그 카드의 놓은 쪽에 더한다.
    const three = A.dropWorkspace(right, '/ws/c', '/ws/a', 'right');
    expect(three.sideBySide).toEqual(['/ws/a', '/ws/c', '/ws/b']);
    expect(A.dropWorkspace(three, '/ws/d', '/ws/c', 'left').sideBySide).toEqual(['/ws/a', '/ws/d', '/ws/c', '/ws/b']);
    expect(A.dropWorkspace(three, '/ws/d', '/ws/c', 'right').sideBySide).toEqual(['/ws/a', '/ws/c', '/ws/d', '/ws/b']);
    expect(A.dropWorkspace(three, '/ws/b', '/ws/a', 'left')).toBe(three);

    // 옆자리가 빈 분할이면 그 자리에 들어간다.
    expect(A.dropWorkspace(A.openSplit(s, '/ws/a'), '/ws/c', '/ws/a', 'left').sideBySide).toEqual(['/ws/a', '/ws/c']);
  });

  // 잡는 결함: 가름선을 끌면 이웃하지 않은 카드 몫도 바뀌거나, 카드가 최소 몫(0.4/카드 수)보다 좁아진다(spec/02 6.1절).
  it('moves only the two cards beside a divider, keeping each above the minimum share', () => {
    let s = ['/ws/a', '/ws/b', '/ws/c'].reduce((x, p) => A.openWorkspace(x, p), initialState());
    s = A.setSideBySide(s, ['/ws/a', '/ws/b', '/ws/c']);
    const moved = A.setSplitSize(s, 3, 0, 0.5);
    expect(moved.splitSizes[0]).toBeCloseTo(0.5);
    expect(moved.splitSizes[1]).toBeCloseTo(1 / 6);
    expect(moved.splitSizes[2]).toBeCloseTo(1 / 3);
    const pinned = A.setSplitSize(s, 3, 0, 0.9);
    expect(pinned.splitSizes[0]).toBeCloseTo(2 / 3 - 0.4 / 3);
    expect(pinned.splitSizes[1]).toBeCloseTo(0.4 / 3);
  });

  // 잡는 결함: 탭을 끌어 옮길 때 나란히 띄운 짝이 떨어지거나 순서가 다른 자리로 간다.
  it('moves a tab, and a pair as one, to the dropped place', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openWorkspace(s, '/ws/b');
    s = A.openWorkspace(s, '/ws/c');
    s = A.moveWorkspace(s, '/ws/a', 2);
    expect(s.workspaces.map((w) => w.path)).toEqual(['/ws/b', '/ws/c', '/ws/a']);

    s = A.setSideBySide(s, ['/ws/b', '/ws/c']);
    s = A.moveWorkspace(s, '/ws/c', 1);
    expect(s.workspaces.map((w) => w.path)).toEqual(['/ws/a', '/ws/b', '/ws/c']);
  });

  // 잡는 결함: 마지막 워크스페이스를 닫으면 가운데가 빈 탭 화면으로 남는다(열린 워크스페이스가 없으면 새 세션 화면, spec/02 6.2절).
  // 홈 화면에서 닫아도 같다.
  it('shows the new session screen once no workspace is open', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.closeWorkspace(s, '/ws/a');
    expect(s.center).toBe('new-session');
    expect(A.setCenter(s, 'tabs').center).toBe('new-session');
    expect(A.setCenter(s, 'home').center).toBe('new-session');
    s = A.setCenter(A.openWorkspace(s, '/ws/a'), 'home');
    expect(A.closeWorkspace(s, '/ws/a').center).toBe('new-session');
    // 설정 화면에서 ⇧⌘W로 마지막을 닫아도 같다. 워크스페이스가 없을 때 설정을 여는 것은 그대로 된다.
    s = A.setCenter(s, 'settings');
    s = A.closeWorkspace(s, '/ws/a');
    expect(s.center).toBe('new-session');
    expect(A.setCenter(s, 'settings').center).toBe('settings');
  });
});

describe('stepping through workspace tabs', () => {
  const three = () => ['/ws/a', '/ws/b', '/ws/c'].reduce((s, p) => A.openWorkspace(s, p), initialState());

  // 잡는 결함: 끝 탭에서 반대쪽 끝으로 돌지 않거나, ⌃Tab과 ⌃⇧Tab의 방향이 뒤집힌다(spec/02 6.1절).
  it('wraps around at either end', () => {
    const last = three();
    expect(A.stepWorkspace(last, 1).focusPath).toBe('/ws/a');
    expect(A.stepWorkspace(last, -1).focusPath).toBe('/ws/b');
    expect(A.stepWorkspace(A.focusWorkspace(last, '/ws/a'), -1).focusPath).toBe('/ws/c');
  });

  // 잡는 결함: 옆자리가 빈 분할 보기에서 ⌃Tab을 누르면 클릭처럼 다음 워크스페이스가 그 자리에 들어간다.
  it('moves away from an empty split without filling it', () => {
    const s = A.stepWorkspace(A.openSplit(three(), '/ws/a'), 1);
    expect(s.focusPath).toBe('/ws/b');
    expect(s.sideBySide).toBeNull();
    expect(s.splitPending).toBe('/ws/a');
  });
});

describe('opening a workspace without leaving the new session screen', () => {
  // 잡는 결함: 새 세션 화면이 첨부를 저장하려고 새 폴더를 열 때 가운데가 빈 탭 화면으로 바뀐다. 세션 탭이 생긴 뒤에야 탭 화면으로 간다.
  it('keeps the screen with stay and goes to the tabs once a tab opens', () => {
    const from = A.openNewSession(initialState());
    const stayed = A.openWorkspace(from, '/ws/a', { stay: true });
    expect(stayed.workspaces.map((w) => w.path)).toEqual(['/ws/a']);
    expect(stayed.center).toBe('new-session');
    expect(A.openWorkspace(from, '/ws/a').center).toBe('tabs');
    const started = A.startSession(stayed, '/ws/a', { harness: 'claude', prompt: 'hi' });
    expect(started.center).toBe('tabs');
    expect(started.focusPath).toBe('/ws/a');
  });
});

describe('a new session composition', () => {
  // 잡는 결함: 앞서 A에서 고른 폴더가 남아, 초점을 B로 옮기고 ⌘N을 눌러도 새 세션이 A로 간다. 이슈 작업 시작처럼 경로를 넘기면 그 경로다.
  it('starts from the passed path or the focus workspace, not from the folder chosen before', () => {
    let s = A.openWorkspace(A.openWorkspace(initialState(), '/ws/a'), '/ws/b');
    s = A.setNewSessionFolder(s, '/ws/a');
    expect(A.openNewSession(s).newSessionFolder).toBeNull();
    expect(A.openNewSession(s, { workspacePath: '/ws/b', prompt: 'x' }).newSessionFolder).toBe('/ws/b');
  });

  // 잡는 결함: 넘겨받은 내용을 채우고 비울 때 고른 폴더까지 지워 방금 채운 폴더가 초점 워크스페이스로 돌아간다.
  it('keeps the folder when the received draft is cleared', () => {
    const s = A.openNewSession(initialState(), { workspacePath: '/ws/b', prompt: 'x', harness: 'codex' });
    const cleared = A.clearNewSessionDraft(s);
    expect(cleared.newSessionDraft).toBeNull();
    expect(cleared.newSessionFolder).toBe('/ws/b');
  });
});

describe('left panel width', () => {
  // 잡는 결함: 왼쪽 패널을 끌어 264px보다 좁히거나 480px보다 넓힐 수 있다(사용량 줄이 넘치거나 가운데가 너무 좁아진다).
  // 저장된 폭이 범위 밖이면 그대로 되살린다.
  it('stays between 264 and 480', () => {
    const s = initialState();
    expect(A.setLeft(s, { width: 100 }).left.width).toBe(264);
    expect(A.setLeft(s, { width: 900 }).left.width).toBe(480);
    expect(A.restore({ ...(A.serialize(s) as object), left: { open: true, width: 999 } }).left.width).toBe(480);
  });
});

describe('left list', () => {
  // 잡는 결함: 윗단 탭을 닫으면 왼쪽 목록에서도 사라져, 그 워크스페이스의 세션을 다시 열 길이 없어진다.
  it('keeps a workspace listed after its tab closes, and reopens it with the same id', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openWorkspace(s, '/ws/b');
    s = A.applyWorkspaceIds(s, { workspaces: [{ path: '/ws/a', workspaceId: 'A' }, { path: '/ws/b', workspaceId: 'B' }] } as never).state;
    s = A.setSessions(s, '/ws/a', []);
    s = A.closeWorkspace(s, '/ws/a');
    expect(s.workspaces.map((w) => w.path)).toEqual(['/ws/b']);
    expect(s.listed).toEqual(['/ws/a', '/ws/b']);
    expect(A.listedEntry(s, '/ws/a')?.workspaceId).toBe('A');
    expect('/ws/a' in s.sessions).toBe(true);

    s = A.openWorkspace(s, '/ws/a');
    expect(A.findWorkspace(s, '/ws/a')?.workspaceId).toBe('A');
    expect(s.parked).toEqual({});
    expect(s.listed).toEqual(['/ws/a', '/ws/b']);
  });

  // 잡는 결함: 목록에서 빼도 세션 목록이나 닫힌 탭 기록이 남아 core 등록을 풀지 못한다.
  it('forgets a workspace whether its tab is open or closed', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openWorkspace(s, '/ws/b');
    s = A.forgetWorkspace(A.closeWorkspace(s, '/ws/a'), '/ws/a');
    s = A.forgetWorkspace(s, '/ws/b');
    expect(s.listed).toEqual([]);
    expect(s.parked).toEqual({});
    expect(s.workspaces).toEqual([]);
    expect(s.sessions).toEqual({});
  });

  // 잡는 결함: 앱을 다시 켜면 탭만 닫았던 워크스페이스가 왼쪽 목록에서 사라진다.
  it('survives save and restore', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openWorkspace(s, '/ws/b');
    s = A.closeWorkspace(s, '/ws/a');
    const back = A.restore(JSON.parse(JSON.stringify(A.serialize(s))));
    expect(back.listed).toEqual(['/ws/a', '/ws/b']);
    expect(Object.keys(back.parked)).toEqual(['/ws/a']);
    expect(back.workspaces.map((w) => w.path)).toEqual(['/ws/b']);
  });
});

describe('detached windows', () => {
  const place = (s: AppState, id: string) => A.findTab(s, id)!.window;
  /** '/ws/a'의 탭 둘(파일 · 세션 s1)을 새 창 'w'로 옮기고 메인에는 'stay'만 남긴 상태. */
  const detached = () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.setSessions(s, '/ws/a', [item('s1'), item('sub', { parentSessionId: 's1' }), item('other')]);
    s = A.openTab(s, '/ws/a', tab('stay'));
    s = A.openTab(s, '/ws/a', tab('file'));
    s = A.openTab(s, '/ws/a', { id: 'ses', kind: 'session', title: 'x', data: { sessionId: 's1' } });
    s = A.moveTabToWindow(s, 'file', 'w');
    return A.moveTab(A.openTab(A.closeTab(s, 'ses'), '/ws/a', { id: 'ses', kind: 'session', title: 'x', data: { sessionId: 's1' } }), 'ses', A.findTab(s, 'file')!.groupId, 1);
  };

  // 잡는 결함: 새 창을 닫으면 남은 탭이 사라지거나(세션이 끝나고 저장하지 않은 글을 잃는다) 메인 창이 보던 화면이 바뀐다. 마지막 탭이
  // 떠났는데 빈 창이 남는다. 출처: spec/02 6.1절 '새 창을 닫으면', '마지막 탭이 닫히거나 옮겨 가면 창도 닫힌다'.
  it('returns every tab to the main window when a window closes, and drops a window with no tab left', () => {
    let s = detached();
    expect([place(s, 'stay'), place(s, 'file'), place(s, 'ses')]).toEqual([null, 'w', 'w']);
    s = A.openWorkspace(s, '/ws/b');
    const closed = A.closeWindow(s, 'w');
    expect(closed.windows).toEqual([]);
    expect(A.tabsOf(A.findWorkspace(closed, '/ws/a')!).map((t) => t.id).sort()).toEqual(['file', 'ses', 'stay']);
    expect(closed.focusPath).toBe('/ws/b');

    const one = A.moveTabToMain(A.closeTab(s, 'ses'), 'file');
    expect(one.windows).toEqual([]);
    expect([one.focusWindow, one.focusPath, place(one, 'file')]).toEqual([null, '/ws/a', null]);
  });

  // 잡는 결함: 새 창의 세션이 연 서브나 브라우저 탭이 메인 창에 열린다. 에이전트가 연 탭이 사용자가 보던 창에서 초점을 가져간다.
  it('opens what a session starts in the window of that session without moving focus', () => {
    let s = A.focusTab(detached(), 'stay');
    s = A.openSessionTab(s, 'sub', { focus: false });
    s = A.openTab(s, '/ws/a', tab('page', 'browser'), { focus: false, opener: 's1' });
    s = A.openSessionTab(s, 'other', { focus: false });
    expect([A.findSessionTab(s, 'sub')!.window, place(s, 'page'), A.findSessionTab(s, 'other')!.window]).toEqual(['w', 'w', null]);
    expect(s.focusWindow).toBeNull();
    expect(focusedTabId(s)).toBe('stay');
  });

  // 잡는 결함: 새 창에서 연 파일이 메인 창에 열리거나, 메인 창의 다른 프로젝트 파일이 새 창에 섞인다.
  it('opens a file in the focused window only when it belongs to that project', () => {
    let s = A.focusTab(A.openWorkspace(detached(), '/ws/b'), 'file');
    s = A.openFileTab(s, '/ws/a/new.ts');
    const own = A.allTabs(s).find((t) => t.title === 'new.ts')!;
    expect([place(s, own.id), s.focusWindow]).toEqual(['w', 'w']);
    s = A.openFileTab(s, '/ws/b/far.ts');
    const far = A.allTabs(s).find((t) => t.title === 'far.ts')!;
    expect([place(s, far.id), s.focusWindow, s.focusPath]).toEqual([null, null, '/ws/b']);
  });

  // 잡는 결함: 앱을 다시 켜면 새 창의 자리나 탭이 사라진다. 이 기능이 없던 때의 저장본을 읽지 못한다. 같은 세션의 탭이 두 창에 생긴다.
  it('comes back after a restart, once per session, and reads files saved before windows existed', () => {
    const bounds = { x: 40, y: 60, width: 900, height: 700 };
    const s = A.setWindowBounds(detached(), 'w', bounds);
    const saved = JSON.parse(JSON.stringify(A.serialize(s)));
    const back = A.restore(saved);
    expect(back.windows).toEqual(s.windows);

    saved.workspaces[0].groups[0].tabs.push({ id: 'twin', kind: 'session', title: 'x', data: { sessionId: 's1' } });
    const twice = A.restore(saved);
    expect(A.allTabs(twice).filter((t) => A.sessionIdOf(t) === 's1')).toHaveLength(1);

    const { windows: _none, ...old } = saved;
    expect(A.restore(old).windows).toEqual([]);
    expect(A.findTab(A.restore(old), 'stay')).not.toBeNull();
  });

  // 잡는 결함: 프로젝트를 닫아도 그 새 창이 남아 돌아갈 곳 없는 탭이 된다. 다른 프로젝트를 닫았는데 새 창이 함께 닫힌다.
  it('closes with its own project only', () => {
    const s = A.openWorkspace(detached(), '/ws/b');
    expect(A.closeWorkspace(s, '/ws/b').windows).toHaveLength(1);
    expect(A.closeWorkspace(s, '/ws/a').windows).toEqual([]);
  });
});

describe('serialize / restore', () => {
  // 잡는 결함: 창 상태를 저장·복원하는 사이 워크스페이스 순서·탭·분할 비율·초점·나란히 보기·패널이 하나라도 바뀐다.
  // 사용자가 만든 빈 분할이 합쳐지거나 왼쪽 패널 폭이 기본값으로 돌아간다.
  it('round-trips', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openWorkspace(s, '/ws/b');
    s = A.openTab(s, '/ws/a', tab('t1', 'placeholder', { n: 1 }));
    s = A.openTab(s, '/ws/a', tab('t2', 'session', { sessionId: 's2' }), { groupId: A.findTab(s, 't1')!.groupId });
    s = A.splitGroup(s, A.findTab(s, 't2')!.groupId, 'column', 't2');
    const w = A.findWorkspace(s, '/ws/a')!;
    s = A.resizeLayout(s, { path: '/ws/a', window: null }, [], [0.3, 0.7]);
    s = A.focusTab(s, 't1');
    s = A.setGroupLocked(s, A.findTab(s, 't2')!.groupId, true);
    s = A.setSideBySide(s, ['/ws/a', '/ws/b']);
    s = A.setRightPanel(s, { side: 'git', width: 300, open: false });
    s = A.setLeft(s, { open: false, width: 300, listOpen: false, recentOpen: true, folded: ['/ws/c'] });
    s = A.openWorkspace(s, '/ws/c');
    s = A.openTab(s, '/ws/c', tab('only'));
    s = A.splitGroup(s, A.findTab(s, 'only')!.groupId, 'row', 'only');
    s = A.focusWorkspace(s, '/ws/a');
    s = A.setSourceView(s, '/ws/a/rows.csv', true);
    // 탭 화면이 아닌 곳에서 끝내면 새 세션 화면으로 연다.
    s = A.openNewSession(s);
    expect(Object.keys(w.groups)).toHaveLength(2);
    expect(Object.keys(A.findWorkspace(s, '/ws/c')!.groups)).toHaveLength(2);

    expect(A.restore(JSON.parse(JSON.stringify(A.serialize(s))))).toEqual(s);
  });

  // 잡는 결함: 되살릴 수 없는 탭(지워진 세션 등, 종류의 restore가 null)이 빈 탭으로 남거나, 그 탭만 있던 그룹이 빈 칸으로 남는다.
  it('drops tabs that cannot be restored and merges their groups', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openTab(s, '/ws/a', tab('keep'));
    const kept = A.findTab(s, 'keep')!.groupId;
    s = A.openTab(s, '/ws/a', tab('gone', 'session', { sessionId: 'gone' }), { groupId: kept });
    s = A.splitGroup(s, kept, 'row', 'gone');
    // 아직 세션을 받지 못한 세션 탭(되살리지 못한다)이 든 잠긴 칸.
    s = A.startSession(s, '/ws/a', { harness: 'claude', prompt: '' }, 'pending', kept);
    s = A.setGroupLocked(s, kept, true);

    const r = A.restore(JSON.parse(JSON.stringify(A.serialize(s))));
    const w = A.findWorkspace(r, '/ws/a')!;
    expect(A.findTab(r, 'gone')).toBeNull();
    expect(A.groupOrder(w.layout)).toEqual([A.findTab(r, 'keep')!.groupId]);
    expect(w.focusGroupId).toBe(A.findTab(r, 'keep')!.groupId);
    // 세션 탭이 모두 사라졌으니 잠금도 남지 않는다.
    expect(w.groups[w.focusGroupId].locked).toBeUndefined();
  });

  // 잡는 결함: 탭을 보다가 앱을 끝냈는데 다시 열면 새 세션 화면이라 하던 탭으로 한 번 더 가야 한다(VS Code는 그 화면으로 연다).
  // 반대로 새 세션·설정 화면에서 끝냈거나 되살릴 워크스페이스가 없는데 빈 탭 화면으로 연다(spec/02 6.1절).
  it('opens on the tabs only when the app was closed on the tabs with a workspace to show', () => {
    const round = (s: AppState) => A.restore(JSON.parse(JSON.stringify(A.serialize(s))));
    let s = A.openWorkspace(initialState(), '/ws/a');
    expect(round(s).center).toBe('tabs');
    expect(round(A.setCenter(s, 'settings')).center).toBe('new-session');
    expect(round(A.openNewSession(s)).center).toBe('new-session');
    s = A.forgetWorkspace(s, '/ws/a');
    expect(round({ ...s, center: 'tabs' }).center).toBe('new-session');
  });
});

describe('workspace ids from host.workspaces.set', () => {
  // 잡는 결함: 두 경로(심링크 등)가 같은 workspaceId로 풀려도 둘 다 열려 한 워크스페이스가 탭 둘로 갈리거나,
  // 막힌 폴더가 workspaceId 없이 남는다.
  it('drops the later path with the same id and blocked folders', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openWorkspace(s, '/ws/link-to-a');
    s = A.openWorkspace(s, '/ws/blocked');

    const { state, dropped } = A.applyWorkspaceIds(s, {
      workspaces: [
        { path: '/ws/a', workspaceId: 'w1' },
        { path: '/ws/link-to-a', workspaceId: 'w1' },
        { path: '/ws/blocked', workspaceId: null, error: { kind: 'invalid', message: 'not a folder' } },
      ],
    });

    expect(state.workspaces.map((w) => [w.path, w.workspaceId])).toEqual([['/ws/a', 'w1']]);
    expect(dropped).toEqual([
      { path: '/ws/link-to-a', reason: 'duplicate', other: '/ws/a' },
      { path: '/ws/blocked', reason: 'blocked', message: 'not a folder' },
    ]);
  });
});

describe('opening a file that is already open', () => {
  // 잡는 결함: 이미 초점인 편집기 탭을 다른 줄로 다시 열 때 받은 상태(화면이 쥔 store 원본)를 직접 고쳐, 바뀐 것을 store가 모른다.
  it('does not modify the given state', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openFileTab(s, '/ws/a/x.ts', { line: 1 });
    const before = JSON.stringify(s);
    const next = A.openFileTab(s, '/ws/a/x.ts', { line: 9 });
    expect(JSON.stringify(s)).toBe(before);
    expect(A.findWorkspace(next, '/ws/a')!.groups[A.findWorkspace(next, '/ws/a')!.focusGroupId].tabs[0].data).toEqual({
      path: '/ws/a/x.ts',
      line: 9,
    });
  });
});

describe('file rename follows open editor tabs', () => {
  // 잡는 결함: 파일 패널에서 폴더 이름을 바꿨는데 그 아래 파일의 편집기 탭이 옛 경로를 쥐고 있어, 자동 저장이 옛 자리에 파일을
  // 되살린다. 이름 앞부분만 같은 다른 폴더(`/ws/a/lib`와 `/ws/a/lib2`)의 탭까지 옮긴다. 파일 이름을 바꿔도 탭 제목이 옛 이름이다.
  it('moves tabs under the renamed path and leaves look-alike paths alone', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openFileTab(s, '/ws/a/lib/x.ts');
    s = A.openFileTab(s, '/ws/a/lib2/y.ts');
    s = A.renameFileTabs(s, '/ws/a/lib', '/ws/a/src');
    const tabs = Object.values(A.findWorkspace(s, '/ws/a')!.groups).flatMap((g) => g.tabs);
    expect(tabs.map((t) => [(t.data as { path: string }).path, t.title])).toEqual([
      ['/ws/a/src/x.ts', 'x.ts'],
      ['/ws/a/lib2/y.ts', 'y.ts'],
    ]);
    s = A.renameFileTabs(s, '/ws/a/src/x.ts', '/ws/a/src/z.ts');
    expect(A.findWorkspace(s, '/ws/a')!.groups[A.findWorkspace(s, '/ws/a')!.focusGroupId].tabs[0].title).toBe('z.ts');
  });

  // 잡는 결함: 원문으로 보던 CSV의 이름이나 폴더 이름을 바꾸면 본 방식을 잊고 표로 열린다.
  it('keeps the way a renamed file was last viewed', () => {
    let s = A.setSourceView(initialState(), '/ws/a/lib/x.csv', true);
    s = A.setSourceView(s, '/ws/a/lib2/y.csv', true);
    expect(A.renameFileTabs(s, '/ws/a/lib', '/ws/a/src').sourceFiles).toEqual(['/ws/a/src/x.csv', '/ws/a/lib2/y.csv']);
  });
});

// 잡는 결함: 컨텍스트·메모리·설정을 닫으면 보던 화면으로 돌아가야 한다(spec/02 6.5절). 전체 화면끼리 옮겨 다녀도 처음 보던 화면을 기억하고,
// 그 사이 워크스페이스가 다 닫혔으면 새 세션 화면으로 간다.
describe('closing a full screen', () => {
  it('returns to the screen it was opened from, and falls back to the new session screen once no workspace is open', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.openContext(s, '/ws/a', { kind: 'summary' });
    s = A.setCenter(s, 'memory');
    expect(A.closeScreen(s).center).toBe('tabs');
    s = A.closeWorkspace(A.setCenter(s, 'context'), '/ws/a');
    expect(A.closeScreen(s).center).toBe('new-session');
  });
});

describe('adoptWorkspaces', () => {
  // 잡는 결함: 저장소의 워크스페이스를 목록에 더하면서 이미 있던 항목(탭이 열린 것·이름을 바꾼 것)을 덮거나 같은 경로를 두 번 넣는다.
  it('adds only unknown stored workspaces, closed, after the ones already listed', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.adoptWorkspaces(s, [
      { path: '/ws/a', title: 'other', workspaceId: 'x' },
      { path: '/ws/b', title: 'b', workspaceId: 'id-b' },
      { path: '', title: 'no path', workspaceId: 'id-c' },
    ]);
    expect(s.listed).toEqual(['/ws/a', '/ws/b']);
    expect(s.workspaces.map((w) => w.path)).toEqual(['/ws/a']);
    expect(A.listedEntry(s, '/ws/b')).toEqual({ title: 'b', workspaceId: 'id-b' });
    expect(A.adoptWorkspaces(s, [{ path: '/ws/b', title: 'b', workspaceId: 'id-b' }])).toBe(s);
  });

  // 잡는 결함: 보드 등에서 워크스페이스 제목을 고쳐도 왼쪽 목록 · 윗단 탭이 처음 받은 제목에 머문다(제목은 core가 가진다,
  // spec/02 2.7절 보드 이름표). 탭이 열린 것과 닫힌 것(parked)은 제목을 담는 자리가 달라 둘 다 본다.
  it('takes the stored title for a workspace already listed, open or closed', () => {
    let s = A.openWorkspace(initialState(), '/ws/a');
    s = A.applyWorkspaceIds(s, { workspaces: [{ path: '/ws/a', workspaceId: 'id-a' }] } as never).state;
    s = A.adoptWorkspaces(s, [{ path: '/ws/b', title: 'b', workspaceId: 'id-b' }]);
    s = A.adoptWorkspaces(s, [
      { path: '/ws/a', title: '새 이름', workspaceId: 'id-a' },
      { path: '/ws/b', title: '바뀐 b', workspaceId: 'id-b' },
    ]);
    expect(A.listedEntry(s, '/ws/a')?.title).toBe('새 이름');
    expect(A.listedEntry(s, '/ws/b')?.title).toBe('바뀐 b');
  });
});
