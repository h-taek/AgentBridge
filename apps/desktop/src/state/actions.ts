import { containsPath, deviceOf, joinRef, nameOf, pathOf, readRef, relativeTo, samePath } from '../core/ref';
// 앱 상태 규칙(계획 3.4절). 모두 `(s, …) => AppState` 순수 함수이고 받은 상태를 고치지 않는다. store.ts가 같은 이름으로 감싼다.
//
// 규칙(시험 대상):
// - 세션·터미널 탭은 앱 전체에서 세션당 하나다. 이미 열렸으면 openTab·openSessionTab은 focus가 참일 때만 그 탭으로 초점을 옮긴다.
// - 그룹의 마지막 탭을 닫으면 그 그룹은 이웃에 합쳐진다(워크스페이스의 마지막 그룹은 빈 그룹으로 남는다).
// - 칸을 지정하지 않고 새로 여는 탭은 잠긴 칸에 들어가지 않는다. 세션 탭은 잠겼든 아니든 세션 탭이 있는 칸에 모인다(spec/02 6.1절).
// - 나란히 보기에서 한쪽을 닫으면 카드가 풀린다.
// - 새 창은 묶인 워크스페이스와 함께 닫힌다. 탭이 하나도 남지 않은 새 창은 없앤다.
// - restore(serialize(s))는 s와 같다(가운데는 언제나 홈, 세션 목록은 메모리라 싣지 않는다).
// - 열린 워크스페이스가 없으면 홈·탭 화면 대신 새 세션 화면이다(spec/02 6.2절).
import type { HostWorkspacesSetResult, SessionListItem } from '@ergane/ui/protocol';
import { getTabKind } from '../tabs/registry';
import {
  CENTER_MIN_WIDTH,
  LEFT_MAX_WIDTH,
  LEFT_MIN_WIDTH,
  RIGHT_MAX_WIDTH,
  RIGHT_MIN_WIDTH,
  SESSION_KINDS,
  initialState,
  type AppState,
  type Center,
  type ContextDoc,
  type DetachedWindow,
  type DiffSource,
  type Group,
  type Layout,
  type NewSessionDraft,
  type ParkedWorkspace,
  type PendingSession,
  type Tab,
  type TabArea,
  type WindowBounds,
  type WorkspaceView,
} from './model';

let seq = 0;
const salt = Math.random().toString(36).slice(2, 7);
/** 탭·그룹 id. 되살린 상태의 id와 겹치지 않게 문서마다 다른 머리를 붙인다. */
export function newId(prefix: string): string {
  seq += 1;
  return `${prefix}-${salt}${seq}`;
}

/** 세션 목록(메모리)은 복사하지 않고 넘긴다. 나머지는 고쳐도 받은 상태에 닿지 않는 사본이다. */
function draft(s: AppState): AppState {
  const { sessions, ...rest } = s;
  return { ...structuredClone(rest), sessions };
}

export function basename(path: string): string {
  const name = pathOf(path);
  return name === '/' ? deviceOf(path) || name : nameOf(path) || name;
}

const HARNESS_NAME = { claude: 'Claude', codex: 'Codex', agy: 'Antigravity', opencode: 'OpenCode', hermes: 'Hermes' } as const;
/** 모르는 하니스(새 core가 더한 값)는 받은 값 그대로(spec/03 2.2절). */
const harnessName = (h: string): string => HARNESS_NAME[h as keyof typeof HARNESS_NAME] ?? h;

/** 목록·탭에 보일 세션 이름. 이름이 없으면 하니스 이름이다(spec/02 2.5절). */
export function sessionTitle(item: Pick<SessionListItem, 'title' | 'model' | 'shell'>): string {
  if (item.title) return item.title;
  if (item.model) return harnessName(item.model);
  return item.shell ? basename(item.shell) : 'Terminal';
}

// ─── 배치(레이아웃) ───

export function groupOrder(layout: Layout): string[] {
  return 'group' in layout ? [layout.group] : layout.children.flatMap(groupOrder);
}

/** 그룹 하나를 뺀 배치. 그 그룹이 배치 전부면 null. 빈 자리는 바로 앞(없으면 뒤) 이웃이 차지한다. */
function withoutGroup(layout: Layout, groupId: string): Layout | null {
  if ('group' in layout) return layout.group === groupId ? null : layout;
  const children: Layout[] = [];
  const sizes: number[] = [];
  layout.children.forEach((child, i) => {
    const next = withoutGroup(child, groupId);
    if (next) {
      children.push(next);
      sizes.push(layout.sizes[i]);
    } else if (sizes.length > 0) {
      sizes[sizes.length - 1] += layout.sizes[i];
    } else if (i + 1 < layout.sizes.length) {
      // 맨 앞이 빠지면 다음 칸이 그 몫을 받는다.
      layout.sizes[i + 1] += layout.sizes[i];
    }
  });
  if (children.length === 0) return null;
  if (children.length === 1) return children[0];
  return { dir: layout.dir, children, sizes };
}

/** 칸에서 놓을 자리. */
export type Zone = 'center' | 'left' | 'right' | 'up' | 'down';

/** groupId 칸 옆(dir 방향 뒤쪽, before면 앞쪽)에 새 그룹 칸을 둔다. 같은 방향으로 나뉜 줄 안이면 그 줄에 끼워 넣는다. */
function withGroupBeside(layout: Layout, groupId: string, newGroupId: string, dir: 'row' | 'column', before: boolean): Layout {
  if ('group' in layout) {
    if (layout.group !== groupId) return layout;
    const added = { group: newGroupId };
    return { dir, children: before ? [added, layout] : [layout, added], sizes: [0.5, 0.5] };
  }
  const i = layout.children.findIndex((c) => 'group' in c && c.group === groupId);
  if (i >= 0 && layout.dir === dir) {
    const half = layout.sizes[i] / 2;
    const children = [...layout.children];
    const sizes = [...layout.sizes];
    children.splice(before ? i : i + 1, 0, { group: newGroupId });
    sizes.splice(i, 1, half, half);
    return { dir, children, sizes };
  }
  return { ...layout, children: layout.children.map((c) => withGroupBeside(c, groupId, newGroupId, dir, before)) };
}

function emptyGroup(): Group {
  return { id: newId('g'), tabs: [], activeTabId: null };
}

/** w(초안)의 beside 칸 옆에 빈 칸을 둔다. 초점은 옮기지 않는다. */
function addGroup(w: TabArea, beside: string, dir: 'row' | 'column', before: boolean): string {
  const g = emptyGroup();
  w.groups[g.id] = g;
  w.layout = withGroupBeside(w.layout, beside, g.id, dir, before);
  return g.id;
}

/** w(초안)의 맨 왼쪽에 판 높이를 다 쓰는 빈 칸을 둔다. 초점은 옮기지 않는다. */
function addLeftmostGroup(w: TabArea): string {
  const g = emptyGroup();
  w.groups[g.id] = g;
  const added = { group: g.id };
  const l = w.layout;
  if ('dir' in l && l.dir === 'row') {
    const half = l.sizes[0] / 2;
    w.layout = { dir: 'row', children: [added, ...l.children], sizes: [half, half, ...l.sizes.slice(1)] };
  } else {
    w.layout = { dir: 'row', children: [added, l], sizes: [0.5, 0.5] };
  }
  return g.id;
}

// ─── 새 탭이 들어갈 칸(spec/02 6.1절) ───

/** 세션 탭(메인 · 서브)이 있는 칸인가. 터미널 탭은 치지 않는다. */
const holdsSession = (g: Group): boolean => g.tabs.some((t) => t.kind === 'session');

/** 초점 칸, 잠겼으면 최근에 쓴 잠기지 않은 칸. 잠기지 않은 칸이 없으면 초점 칸 오른쪽에 나눈다. */
function unlockedGroup(w: TabArea): string {
  const found = [w.focusGroupId, ...(w.recentGroupIds ?? []), ...groupOrder(w.layout)].find((id) => w.groups[id] && !w.groups[id].locked);
  return found ?? addGroup(w, w.focusGroupId, 'row', false);
}

/** 그 세션을 부른 세션(서브의 부모, 그 탭이 없으면 그 위)의 탭 자리. */
function callerPlace(s: AppState, path: string, sessionId: string): TabPlace | null {
  const parents = new Map((s.sessions[path] ?? []).map((i) => [i.sessionId, i.parentSessionId]));
  for (let id = parents.get(sessionId); id; id = parents.get(id)) {
    const at = findSessionTab(s, id);
    if (at?.path === path) return at;
  }
  return null;
}

/**
 * 세션 탭이 들어갈 칸. 부른 세션의 칸, 세션 탭이 있는 칸(세션 탭만 있는 칸 → 초점 칸 → 맨 왼쪽), 둘 다 없으면 빈 칸 하나뿐일 때
 * 그 칸, 아니면 맨 왼쪽에 새로 만든 칸.
 */
function sessionGroup(w: TabArea, caller: string | null): string {
  if (caller) return caller;
  const order = groupOrder(w.layout);
  const holding = order.filter((id) => holdsSession(w.groups[id]));
  if (holding.length > 0) {
    const pure = holding.filter((id) => w.groups[id].tabs.every((t) => t.kind === 'session'));
    const pool = pure.length > 0 ? pure : holding;
    return pool.includes(w.focusGroupId) ? w.focusGroupId : pool[0];
  }
  return order.length === 1 && w.groups[order[0]].tabs.length === 0 ? order[0] : addLeftmostGroup(w);
}

export function emptyWorkspace(path: string): WorkspaceView {
  const g = emptyGroup();
  return { path, workspaceId: null, title: basename(path), groups: { [g.id]: g }, layout: { group: g.id }, focusGroupId: g.id };
}

// ─── 찾기 ───

export function findWorkspace(s: AppState, path: string | null): WorkspaceView | undefined {
  return path === null ? undefined : s.workspaces.find((w) => samePath(w.path, path));
}

/** 탭 칸을 가진 자리: 메인 창의 워크스페이스 카드이거나 새 창. */
export type View = WorkspaceView | DetachedWindow;
/** 자리를 가리킨다. `window`가 null이면 메인 창의 그 워크스페이스다. */
export interface ViewRef {
  path: string;
  window: string | null;
}

export const windowOf = (v: View): string | null => ('id' in v ? v.id : null);
export const allViews = (s: AppState): View[] => [...s.workspaces, ...s.windows];
export const viewAt = (s: AppState, at: ViewRef): View | undefined =>
  at.window === null ? findWorkspace(s, at.path) : s.windows.find((w) => w.id === at.window);
/** 칸 id는 앱 전체에서 하나다. */
export const viewOfGroup = (s: AppState, groupId: string): View | undefined => allViews(s).find((w) => groupId in w.groups);
/** 초점이 있는 창이 보고 있는 자리. */
export const focusedView = (s: AppState): View | undefined =>
  s.focusWindow === null ? findWorkspace(s, s.focusPath) : s.windows.find((w) => w.id === s.focusWindow);
/** 초점이 있는 창의 워크스페이스. */
export const activePath = (s: AppState): string | null => focusedView(s)?.path ?? null;
export const tabsOf = (v: TabArea): Tab[] => Object.values(v.groups).flatMap((g) => g.tabs);
/** 모든 창의 열린 탭. */
export const allTabs = (s: AppState): Tab[] => allViews(s).flatMap(tabsOf);
/** 그 워크스페이스의 탭을 여는 자리: 초점이 있는 창이 그 워크스페이스의 것이면 그 창, 아니면 메인 창. */
const viewFor = (s: AppState, path: string): View | undefined => {
  const v = focusedView(s);
  return v?.path === path ? v : findWorkspace(s, path);
};

export interface TabPlace extends ViewRef {
  groupId: string;
  tab: Tab;
  index: number;
}

function findPlace(s: AppState, is: (tab: Tab) => boolean): TabPlace | null {
  for (const w of allViews(s)) {
    for (const g of Object.values(w.groups)) {
      const index = g.tabs.findIndex(is);
      if (index >= 0) return { path: w.path, window: windowOf(w), groupId: g.id, tab: g.tabs[index], index };
    }
  }
  return null;
}

export const findTab = (s: AppState, tabId: string): TabPlace | null => findPlace(s, (t) => t.id === tabId);

export function sessionIdOf(tab: Tab): string | null {
  if (!SESSION_KINDS.has(tab.kind)) return null;
  const data = tab.data as { sessionId?: unknown } | null;
  return typeof data?.sessionId === 'string' ? data.sessionId : null;
}

export const findSessionTab = (s: AppState, sessionId: string): TabPlace | null => findPlace(s, (t) => sessionIdOf(t) === sessionId);

/** 고정된 세션의 탭인가(spec/02 2.2절). */
export function isPinnedTab(s: AppState, tab: Tab): boolean {
  const id = sessionIdOf(tab);
  return id !== null && Object.values(s.sessions).some((items) => items.some((i) => i.sessionId === id && i.pinnedAt));
}

/** 칸마다 고정된 탭을 맨 앞에 모은다. 그 밖의 순서는 그대로다. */
export function pinnedFirst(s: AppState): AppState {
  const pinned = new Set(Object.values(s.sessions).flatMap((items) => items.flatMap((i) => (i.pinnedAt ? [i.sessionId] : []))));
  const isPinned = (tab: Tab) => pinned.has(sessionIdOf(tab) ?? '');
  const mixed = (tabs: Tab[]) => tabs.some((tab, i) => i > 0 && isPinned(tab) && !isPinned(tabs[i - 1]));
  if (pinned.size === 0 || !allViews(s).some((w) => Object.values(w.groups).some((g) => mixed(g.tabs)))) return s;
  const n = draft(s);
  for (const w of allViews(n))
    for (const g of Object.values(w.groups)) g.tabs = [...g.tabs.filter(isPinned), ...g.tabs.filter((tab) => !isPinned(tab))];
  return n;
}

/** 열린 워크스페이스의 고정된 세션 가운데 탭이 없는 것을 연다. 보던 화면은 그대로 둔다. */
export function openPinned(s: AppState, path: string): AppState {
  if (!findWorkspace(s, path)) return s;
  return (s.sessions[path] ?? [])
    .filter((i) => i.pinnedAt)
    .sort((a, b) => a.pinnedAt!.localeCompare(b.pinnedAt!))
    .reduce((n, i) => openSessionTab(n, i.sessionId, { focus: false }), s);
}

/** state.sessions에서 그 세션의 워크스페이스를 찾는다. 없으면 null(store가 목록을 다시 받아 찾는다). */
export function workspaceOfSession(s: AppState, sessionId: string): string | null {
  for (const [path, items] of Object.entries(s.sessions)) {
    if (items.some((i) => i.sessionId === sessionId)) return path;
  }
  return null;
}

/** 화면에 보이는 워크스페이스: 나란히 보기에 초점이 있으면 그 묶음 전부(왼쪽부터), 아니면 초점 하나. */
export function visibleWorkspaces(s: AppState): string[] {
  if (s.focusPath === null) return [];
  if (s.sideBySide?.includes(s.focusPath)) return [...s.sideBySide];
  return [s.focusPath];
}

/** 옆자리가 빈 분할 보기를 지금 보고 있는가. */
export function pendingSplitShown(s: AppState): boolean {
  return s.center === 'tabs' && s.splitPending !== null && s.splitPending === s.focusPath;
}

// ─── 워크스페이스 ───

/** `stay`면 보던 화면(center)과 초점을 옮기지 않고 목록에만 더한다(새 세션 화면이 세션을 시작하기 전에 폴더를 열 때). */
export function openWorkspace(s: AppState, path: string, opts: { stay?: boolean; now?: string } = {}): AppState {
  path = findWorkspace(s, path)?.path ?? Object.keys(s.parked).find((saved) => samePath(saved, path)) ?? readRef(path);
  const n = draft(s);
  n.opened[path] = opts.now ?? new Date().toISOString();
  if (!findWorkspace(n, path)) {
    const w = emptyWorkspace(path);
    // 탭만 닫았던 워크스페이스면 이름과 core id를 그대로 잇는다.
    const parked = n.parked[path];
    if (parked) {
      w.title = parked.title;
      w.workspaceId = parked.workspaceId;
      delete n.parked[path];
    }
    n.workspaces.push(w);
  }
  if (!n.listed.includes(path)) n.listed.push(path);
  if (opts.stay) {
    n.focusPath ??= path;
    return n;
  }
  toMain(n);
  n.focusPath = path;
  n.center = 'tabs';
  return n;
}

/** n(초안)의 초점을 메인 창으로 옮긴다. 메인 창에만 있는 화면을 여는 동작이 부른다. */
function toMain(n: AppState): void {
  n.focusWindow = null;
}

/** 윗단 탭을 닫는다. 그 워크스페이스에 묶인 새 창도 함께 닫는다. 왼쪽 목록에는 남는다(parked, 세션 목록도 그대로). */
export function closeWorkspace(s: AppState, path: string): AppState {
  const i = s.workspaces.findIndex((w) => w.path === path);
  if (i < 0) return s;
  const n = draft(s);
  const [w] = n.workspaces.splice(i, 1);
  n.parked[path] = { title: w!.title, workspaceId: w!.workspaceId };
  if (!n.listed.includes(path)) n.listed.push(path);
  if (n.sideBySide?.includes(path)) withGroup(n, n.sideBySide.filter((p) => p !== path));
  if (n.splitPending === path) n.splitPending = null;
  n.windows = n.windows.filter((x) => x.path !== path);
  if (!focusedView(n)) toMain(n);
  if (n.focusPath === path) n.focusPath = (n.workspaces[i] ?? n.workspaces[i - 1])?.path ?? null;
  // 마지막 워크스페이스를 닫으면 어느 화면에서 닫았든 새 세션 화면이다(컨텍스트·메모리·설정에서 ⇧⌘W).
  if (n.workspaces.length === 0) n.center = 'new-session';
  return n;
}

/**
 * Ergane 저장소의 워크스페이스를 왼쪽 목록에 더한다(앱이 연 적 없는 것도 — 다른 화면이 만든 것까지 지울 수 있게).
 * 없던 것만 탭이 닫힌 채(parked)로 뒤에 붙인다. 이미 있는 항목은 같은 워크스페이스(id가 같음)일 때 제목만 저장소 것으로 맞춘다
 * — 제목은 core가 가진다(보드 등에서 고친 제목).
 */
export function adoptWorkspaces(s: AppState, found: readonly { path: string; title: string; workspaceId: string }[]): AppState {
  const fresh = found.filter((w) => w.path !== '' && !s.listed.includes(w.path) && !findWorkspace(s, w.path));
  const retitled = found.filter((w) => {
    const e = w.path === '' ? null : listedEntry(s, w.path);
    return e !== null && e.workspaceId === w.workspaceId && e.title !== w.title;
  });
  if (fresh.length === 0 && retitled.length === 0) return s;
  const n = draft(s);
  for (const w of retitled) {
    const open = findWorkspace(n, w.path);
    if (open) open.title = w.title;
    else if (n.parked[w.path]) n.parked[w.path].title = w.title;
  }
  for (const w of fresh) {
    if (n.listed.includes(w.path)) continue;
    n.parked[w.path] = { title: w.title, workspaceId: w.workspaceId };
    n.listed.push(w.path);
  }
  return n;
}

/** 왼쪽 목록에서 뺀다(탭이 열려 있으면 탭도 닫는다). core 등록과 세션 목록도 함께 놓는다. */
export function forgetWorkspace(s: AppState, path: string): AppState {
  if (!s.listed.includes(path) && !findWorkspace(s, path)) return s;
  const n = draft(closeWorkspace(s, path));
  delete n.parked[path];
  n.listed = n.listed.filter((p) => p !== path);
  n.left.folded = n.left.folded.filter((p) => p !== path);
  delete n.opened[path];
  const { [path]: _gone, ...sessions } = n.sessions;
  n.sessions = sessions;
  return n;
}

/** 왼쪽 목록의 워크스페이스 이름과 core id(탭이 열렸든 닫혔든). */
export function listedEntry(s: AppState, path: string): ParkedWorkspace | null {
  const w = findWorkspace(s, path);
  if (w) return { title: w.title, workspaceId: w.workspaceId };
  return s.parked[path] ?? null;
}

/** 열린 워크스페이스가 없으면 가운데는 홈·탭 화면이 아니라 새 세션 화면이다(spec/02 6.2절). 그 밖의 화면은 그대로 둔다. */
function settleCenter(n: AppState): void {
  if (n.workspaces.length === 0 && (n.center === 'tabs' || n.center === 'home')) n.center = 'new-session';
}

export function focusWorkspace(s: AppState, path: string): AppState {
  if (!findWorkspace(s, path)) return s;
  // 옆자리가 빈 분할 보기를 보고 있을 때 다른 워크스페이스를 고르면 그 자리에 들어간다(Chrome 분할 보기).
  if (pendingSplitShown(s) && path !== s.splitPending) return setSideBySide(s, [s.splitPending!, path]);
  const n = draft(s);
  toMain(n);
  n.focusPath = path;
  n.center = 'tabs';
  return n;
}

/** 윗단 워크스페이스 탭을 왼쪽부터의 순서로 하나 옮긴다(⌃Tab·⌃⇧Tab). 끝에서는 반대쪽 끝으로 돈다.
 *  클릭(focusWorkspace)과 달리 옆자리가 빈 분할 보기를 채우지 않는다. */
export function stepWorkspace(s: AppState, dir: 1 | -1): AppState {
  const count = s.workspaces.length;
  if (count === 0) return s;
  const at = s.workspaces.findIndex((w) => w.path === s.focusPath);
  const next = at === -1 ? (dir === 1 ? 0 : count - 1) : (at + dir + count) % count;
  const n = draft(s);
  toMain(n);
  n.focusPath = s.workspaces[next].path;
  n.center = 'tabs';
  return n;
}

/** 같은 몫으로 나눈 카드 몫. */
export function equalSizes(count: number): number[] {
  return Array.from({ length: count }, () => 1 / count);
}

/** 카드 하나가 갖는 가장 작은 몫(두 카드면 0.2). */
const minShare = (count: number) => 0.4 / count;

/** n(초안)의 묶음을 group으로 바꾼다. 둘보다 적으면 푼다. 카드 수가 바뀌면 같은 몫으로 다시 나눈다. */
function withGroup(n: AppState, group: string[]): void {
  if (group.length < 2) {
    n.sideBySide = null;
    return;
  }
  n.sideBySide = group;
  if (n.splitSizes.length !== group.length) n.splitSizes = equalSizes(group.length);
}

/**
 * group(왼쪽부터)을 나란히 띄운다. 윗단 탭 줄에서도 맨 앞 구성원 자리에 이 순서로 붙여 놓는다. 둘보다 적으면 나란히 보기를 푼다.
 * 초점이 묶음 밖이면 맨 앞 구성원으로 옮긴다.
 */
export function setSideBySide(s: AppState, group: string[]): AppState {
  const n = draft(s);
  toMain(n);
  n.splitPending = null;
  const members = [...new Set(group)].filter((p) => findWorkspace(n, p));
  if (members.length < 2) {
    n.sideBySide = null;
    return n;
  }
  const at = Math.min(...members.map((p) => n.workspaces.findIndex((w) => w.path === p)));
  const byPath = new Map(n.workspaces.map((w) => [w.path, w]));
  const rest = n.workspaces.filter((w) => !members.includes(w.path));
  const before = rest.filter((w) => n.workspaces.indexOf(w) < at);
  n.workspaces = [...before, ...members.map((p) => byPath.get(p)!), ...rest.slice(before.length)];
  withGroup(n, members);
  if (!members.includes(n.focusPath ?? '')) n.focusPath = members[0];
  n.center = 'tabs';
  return n;
}

/** 카드 하나를 나란히 보기에서 뺀다(카드의 닫기 꼬리). 하나만 남으면 푼다. 뺀 카드에 초점이 있었으면 옆 카드로 옮긴다. */
export function removeFromSplit(s: AppState, path: string): AppState {
  const group = s.sideBySide;
  if (!group?.includes(path)) return s;
  const n = draft(s);
  const i = group.indexOf(path);
  const rest = group.filter((p) => p !== path);
  withGroup(n, rest);
  if (n.focusPath === path) n.focusPath = rest[Math.min(i, rest.length - 1)];
  return n;
}

/**
 * 워크스페이스 탭을 화면의 카드 target 위에 끌어 놓는다(세션 탭을 칸에 놓아 나누듯). target의 놓은 쪽 옆에 새 카드로 더한다.
 * 옆자리가 빈 분할이면 그 자리에 넣는다. 이미 보이는 워크스페이스는 그대로다.
 */
export function dropWorkspace(s: AppState, path: string, target: string, side: 'left' | 'right'): AppState {
  if (s.center !== 'tabs' || !findWorkspace(s, path)) return s;
  if (pendingSplitShown(s)) return path === s.splitPending ? s : setSideBySide(s, [s.splitPending!, path]);
  const shown = visibleWorkspaces(s);
  const at = shown.indexOf(target);
  if (at < 0 || shown.includes(path)) return s;
  const group = [...shown];
  group.splice(side === 'left' ? at : at + 1, 0, path);
  const n = setSideBySide(s, group);
  n.focusPath = path;
  return n;
}

/** 윗단 탭 순서를 바꾼다: path의 탭(나란히 띄운 묶음이면 묶음 전체)을 탭 묶음 순서 to 자리로 옮긴다(Chrome 탭 끌기). */
export function moveWorkspace(s: AppState, path: string, to: number): AppState {
  const group = s.sideBySide;
  const units: string[][] = [];
  for (const w of s.workspaces) {
    if (group?.includes(w.path)) {
      if (w.path === group[0]) units.push([...group]);
      continue;
    }
    units.push([w.path]);
  }
  const from = units.findIndex((u) => u.includes(path));
  const at = Math.max(0, Math.min(units.length - 1, to));
  if (from < 0 || from === at) return s;
  const [moved] = units.splice(from, 1);
  units.splice(at, 0, moved!);
  const n = draft(s);
  const byPath = new Map(n.workspaces.map((w) => [w.path, w]));
  n.workspaces = units.flat().map((p) => byPath.get(p)!);
  return n;
}

/**
 * count개 카드 중 i번째와 i+1번째 사이 가름선을 판 폭의 boundary(0~1) 자리로 옮긴다. 두 카드만 몫이 바뀌고 각자 최소 몫을 지킨다.
 * 지금 몫이 다른 카드 수의 것이면(옆자리가 빈 분할 등) 같은 몫에서 시작한다.
 */
export function setSplitSize(s: AppState, count: number, i: number, boundary: number): AppState {
  const sizes = s.splitSizes.length === count ? [...s.splitSizes] : equalSizes(count);
  const start = sizes.slice(0, i).reduce((a, b) => a + b, 0);
  const pair = sizes[i] + sizes[i + 1];
  const min = minShare(count);
  const left = Math.max(min, Math.min(pair - min, boundary - start));
  if (left === sizes[i] && s.splitSizes.length === count) return s;
  sizes[i] = left;
  sizes[i + 1] = pair - left;
  const n = draft(s);
  n.splitSizes = sizes;
  return n;
}

/** 분할 보기로 연다: 이 워크스페이스를 한쪽에 두고 옆자리는 비운다(Chrome 분할 보기). 이미 나란히 보던 묶음은 푼다. */
export function openSplit(s: AppState, path: string): AppState {
  if (!findWorkspace(s, path)) return s;
  const n = draft(s);
  toMain(n);
  n.sideBySide = null;
  n.splitPending = path;
  n.focusPath = path;
  n.center = 'tabs';
  return n;
}

/** 분할 보기를 닫는다(묶음이든 빈 옆자리든). */
export function closeSplit(s: AppState): AppState {
  const n = draft(s);
  n.sideBySide = null;
  n.splitPending = null;
  return n;
}

/**
 * 경로마다 core가 돌려준 workspaceId를 넣는다. 막힌 폴더와 앞 경로와 같은 id로 풀린 경로는 빼고 알릴 것으로 돌려준다.
 * 그사이 지운 프로젝트(`deleted`)는 저장할 것이 있을 수 있어 빼지 않고 경로만 돌려준다.
 */
export function applyWorkspaceIds(
  s: AppState,
  result: HostWorkspacesSetResult,
): { state: AppState; dropped: { path: string; reason: 'blocked' | 'duplicate'; message?: string; other?: string }[]; deleted: string[] } {
  let n = draft(s);
  const deleted: string[] = [];
  const dropped: { path: string; reason: 'blocked' | 'duplicate'; message?: string; other?: string }[] = [];
  const owner = new Map<string, string>();
  for (const path of [...n.listed]) {
    const answer = result.workspaces.find((r) => r.path === path);
    if (!answer) continue;
    if (answer.deleted) {
      deleted.push(path);
      continue;
    }
    if (answer.workspaceId === null) {
      dropped.push({ path, reason: 'blocked', message: answer.error?.message });
      n = forgetWorkspace(n, path);
      continue;
    }
    const first = owner.get(answer.workspaceId);
    if (first !== undefined) {
      dropped.push({ path, reason: 'duplicate', other: first });
      n = forgetWorkspace(n, path);
      continue;
    }
    owner.set(answer.workspaceId, path);
    const w = findWorkspace(n, path);
    if (w) w.workspaceId = answer.workspaceId;
    else if (n.parked[path]) n.parked[path].workspaceId = answer.workspaceId;
  }
  return { state: n, dropped, deleted };
}

export function setSessions(s: AppState, path: string, items: SessionListItem[]): AppState {
  if (!s.listed.includes(path)) return s;
  return { ...s, sessions: { ...s.sessions, [path]: items } };
}

// ─── 탭 ───

function focusOn(n: AppState, w: View, groupId: string, tabId: string | null): void {
  const g = w.groups[groupId];
  if (tabId !== null) g.activeTabId = tabId;
  if (groupId !== w.focusGroupId) w.recentGroupIds = [...new Set([groupId, w.focusGroupId, ...(w.recentGroupIds ?? [])])];
  w.focusGroupId = groupId;
  n.focusWindow = windowOf(w);
  if (n.focusWindow !== null) return;
  n.focusPath = w.path;
  n.center = 'tabs';
}

/** 칸을 짚지 않은 새 탭이 w에서 들어갈 칸(spec/02 6.1절). `caller`는 그 세션을 부른 세션의 칸이다. 세션 칸을 시작할 때 한 번 잠근다. */
function groupFor(w: TabArea, tab: Tab, caller: string | null): Group {
  const first = tab.kind === 'session' && !Object.values(w.groups).some(holdsSession);
  const g = w.groups[tab.kind === 'session' ? sessionGroup(w, caller) : unlockedGroup(w)];
  if (first) g.locked = true;
  return g;
}

export interface OpenTabOptions {
  groupId?: string;
  /** 이 탭 바로 뒤에 둔다. 없으면 그 칸에서 보던 탭 뒤다. */
  after?: string;
  focus?: boolean;
  /** 이 탭을 연 세션. 그 세션의 탭이 있는 창에 연다. */
  opener?: string;
}

export function openTab(s: AppState, path: string, tab: Tab, opts: OpenTabOptions = {}): AppState {
  const focus = opts.focus ?? true;
  // 같은 id(또는 같은 세션)의 탭이 이미 있으면 새로 만들지 않고 그 탭으로 초점만 옮긴다(focus가 참일 때).
  const sessionId = sessionIdOf(tab);
  const open = findTab(s, tab.id) ?? (sessionId !== null ? findSessionTab(s, sessionId) : null);
  if (open) return focus ? focusTab(s, open.tab.id) : s;
  let n = findWorkspace(s, path) ? draft(s) : openWorkspace(s, path);
  if (!focus && n !== s && !findWorkspace(s, path)) {
    // 초점을 옮기지 않는 열기: 워크스페이스는 열되 보던 화면은 그대로 둔다.
    n.focusWindow = s.focusWindow;
    n.focusPath = s.focusPath ?? path;
    n.center = s.center;
  }
  // groupId는 사용자가 짚은 칸(칸의 '+', 끌어 놓기, 옆 칸에 열기)이라 잠겨 있어도 거기에 연다.
  const pickedView = opts.groupId === undefined ? undefined : viewOfGroup(n, opts.groupId);
  const picked = pickedView?.path === path ? pickedView.groups[opts.groupId!] : undefined;
  const opener = opts.opener === undefined ? null : findSessionTab(n, opts.opener);
  const caller = opener?.path === path ? opener : sessionId === null ? null : callerPlace(n, path, sessionId);
  const w = (picked && pickedView) ?? (caller ? viewAt(n, caller)! : focus ? viewFor(n, path)! : findWorkspace(n, path)!);
  // 짚은 칸에 열 때는 빈 칸 하나뿐이었을 때만 세션 칸으로 잠근다.
  if (picked && tab.kind === 'session' && Object.keys(w.groups).length === 1 && picked.tabs.length === 0) picked.locked = true;
  const g = picked ?? groupFor(w, tab, caller?.groupId ?? null);
  const at = g.tabs.findIndex((t) => t.id === (opts.after ?? g.activeTabId));
  g.tabs.splice(at < 0 ? g.tabs.length : at + 1, 0, tab);
  if (focus) focusOn(n, w, g.id, tab.id);
  else if (g.activeTabId === null) g.activeTabId = tab.id;
  return n;
}

/** n(초안)에서 탭 하나를 뺀다. 보던 탭이면 같은 칸의 `next`, 없으면 이웃을 보인다. 빈 그룹은 이웃에 합친다(마지막 그룹은 남긴다). 탭이 하나도 남지 않은 새 창은 없앤다. */
function takeTab(n: AppState, place: TabPlace, next?: string): Tab {
  const w = viewAt(n, place)!;
  const g = w.groups[place.groupId];
  const [tab] = g.tabs.splice(place.index, 1);
  // 마지막 세션 탭이 빠지면 남은 칸의 잠금을 푼다.
  if (tab.kind === 'session' && !Object.values(w.groups).some(holdsSession)) delete g.locked;
  if (g.activeTabId === tab.id) g.activeTabId = (g.tabs.find((t) => t.id === next) ?? g.tabs[place.index] ?? g.tabs[place.index - 1])?.id ?? null;
  if (g.tabs.length === 0) removeEmptyGroup(w, g.id);
  // 빈 칸 하나만 남으면 직접 잠근 것도 푼다.
  const left = Object.values(w.groups);
  if (left.length === 1 && left[0].tabs.length === 0) delete left[0].locked;
  if (place.window !== null && tabsOf(w).length === 0) dropWindow(n, place.window);
  return tab;
}

function dropWindow(n: AppState, id: string): void {
  n.windows = n.windows.filter((w) => w.id !== id);
  if (n.focusWindow === id) toMain(n);
}

/** 탭 하나를 닫는다. beforeClose 확인은 store 몫이다. */
export function closeTab(s: AppState, tabId: string, next?: string): AppState {
  const place = findTab(s, tabId);
  if (!place) return s;
  const n = draft(s);
  takeTab(n, place, next);
  return n;
}

// ─── 새 창(spec/02 6.1절) ───

/** 탭을 떼어 새 창(`id`)으로 옮긴다. */
export function moveTabToWindow(s: AppState, tabId: string, id: string = newId('w'), bounds: WindowBounds | null = null): AppState {
  const place = findTab(s, tabId);
  if (!place) return s;
  const n = draft(s);
  const tab = takeTab(n, place);
  const g = emptyGroup();
  const w: DetachedWindow = { id, path: place.path, bounds, groups: { [g.id]: g }, layout: { group: g.id }, focusGroupId: g.id };
  groupFor(w, tab, null).tabs.push(tab);
  n.windows.push(w);
  focusOn(n, w, g.id, tab.id);
  return n;
}

/** n(초안)에서 새 창의 탭 하나를 메인 창의 그 워크스페이스로 옮긴다. 보던 탭은 바꾸지 않는다. */
function sendToMain(n: AppState, place: TabPlace): string {
  const tab = takeTab(n, place);
  const w = findWorkspace(n, place.path)!;
  const caller = tab.kind === 'session' ? callerPlace(n, place.path, sessionIdOf(tab) ?? '') : null;
  const g = groupFor(w, tab, caller?.window === null ? caller.groupId : null);
  g.tabs.push(tab);
  g.activeTabId ??= tab.id;
  return g.id;
}

/** 새 창의 탭 하나를 메인 창으로 옮기고 그 탭을 보인다. */
export function moveTabToMain(s: AppState, tabId: string): AppState {
  const place = findTab(s, tabId);
  if (!place || place.window === null) return s;
  const n = draft(s);
  const groupId = sendToMain(n, place);
  focusOn(n, findWorkspace(n, place.path)!, groupId, tabId);
  return n;
}

/** 새 창을 닫는다. 남은 탭은 모두 메인 창의 그 워크스페이스로 돌아간다. 메인 창에서 보던 화면은 그대로다. */
export function closeWindow(s: AppState, id: string): AppState {
  const w = s.windows.find((x) => x.id === id);
  if (!w) return s;
  const n = draft(s);
  for (const gid of groupOrder(w.layout)) for (const tab of w.groups[gid].tabs) sendToMain(n, findTab(n, tab.id)!);
  dropWindow(n, id);
  return n;
}

/** 초점이 옮겨 간 창을 적는다(macOS가 알린다). */
export function setFocusWindow(s: AppState, id: string | null): AppState {
  if (s.focusWindow === id || (id !== null && !s.windows.some((w) => w.id === id))) return s;
  return { ...s, focusWindow: id };
}

export function setWindowBounds(s: AppState, id: string, bounds: WindowBounds): AppState {
  if (!s.windows.some((w) => w.id === id)) return s;
  return { ...s, windows: s.windows.map((w) => (w.id === id ? { ...w, bounds } : w)) };
}

/** 탭의 데이터를 바꾼다(새 세션 탭이 session.create 답을 받아 { pending }을 { sessionId }로). 배치·초점은 그대로 둔다. */
export function setTabData(s: AppState, tabId: string, data: unknown): AppState {
  const place = findTab(s, tabId);
  if (!place) return s;
  const n = draft(s);
  viewAt(n, place)!.groups[place.groupId].tabs[place.index].data = structuredClone(data);
  return n;
}

function removeEmptyGroup(w: TabArea, groupId: string): void {
  const order = groupOrder(w.layout);
  if (order.length <= 1) return;
  const layout = withoutGroup(w.layout, groupId);
  if (!layout) return;
  const i = order.indexOf(groupId);
  delete w.groups[groupId];
  if (w.recentGroupIds) w.recentGroupIds = w.recentGroupIds.filter((id) => id !== groupId);
  w.layout = layout;
  if (w.focusGroupId === groupId) w.focusGroupId = order[i - 1] ?? order[i + 1];
}

export function closeTabs(s: AppState, tabIds: readonly string[]): AppState {
  return tabIds.reduce((n, id) => closeTab(n, id), s);
}

export function focusTab(s: AppState, tabId: string): AppState {
  const place = findTab(s, tabId);
  if (!place) return s;
  const w = viewAt(s, place)!;
  const shown = place.window === null ? s.center === 'tabs' && s.focusPath === place.path : true;
  if (shown && s.focusWindow === place.window && w.focusGroupId === place.groupId && w.groups[place.groupId].activeTabId === tabId) {
    return s;
  }
  const n = draft(s);
  focusOn(n, viewAt(n, place)!, place.groupId, tabId);
  return n;
}

/** 같은 창의 같은 워크스페이스 안에서만 옮긴다. 비게 된 그룹은 이웃에 합친다. */
export function moveTab(s: AppState, tabId: string, groupId: string, index: number): AppState {
  const place = findTab(s, tabId);
  if (!place) return s;
  const n = draft(s);
  const w = viewAt(n, place)!;
  const to = w.groups[groupId];
  if (!to) return s;
  const from = w.groups[place.groupId];
  const [tab] = from.tabs.splice(place.index, 1);
  const at = from === to && index > place.index ? index - 1 : index;
  to.tabs.splice(Math.max(0, Math.min(at, to.tabs.length)), 0, tab);
  if (from !== to && from.activeTabId === tabId) {
    from.activeTabId = (from.tabs[place.index] ?? from.tabs[place.index - 1])?.id ?? null;
  }
  focusOn(n, w, to.id, tabId);
  if (from !== to && from.tabs.length === 0) removeEmptyGroup(w, from.id);
  return n;
}

/**
 * 그룹을 나눈다(dir 'row' 오른쪽, 'column' 아래쪽). tabId(없으면 그 그룹의 고른 탭)를 새 그룹으로 옮긴다.
 * 그룹에 그 탭 하나뿐이면 옮기지 않고 빈 새 그룹을 둔다(세션 탭은 세션당 하나라 복제하지 않는다).
 */
export function splitGroup(s: AppState, groupId: string, dir: 'row' | 'column', tabId?: string, before = false): AppState {
  if (!viewOfGroup(s, groupId)) return s;
  const n = draft(s);
  const w = viewOfGroup(n, groupId)!;
  const from = w.groups[groupId];
  const g = w.groups[addGroup(w, groupId, dir, before)];
  const moving = tabId ?? from.activeTabId;
  const index = from.tabs.findIndex((t) => t.id === moving);
  if (index >= 0 && from.tabs.length > 1) {
    const [tab] = from.tabs.splice(index, 1);
    g.tabs.push(tab);
    g.activeTabId = tab.id;
    if (from.activeTabId === tab.id) from.activeTabId = (from.tabs[index] ?? from.tabs[index - 1])?.id ?? null;
  }
  focusOn(n, w, g.id, g.activeTabId);
  return n;
}

/** 칸을 잠그거나 푼다. */
export function setGroupLocked(s: AppState, groupId: string, locked: boolean): AppState {
  const w0 = viewOfGroup(s, groupId);
  if (!w0 || !!w0.groups[groupId].locked === locked) return s;
  const n = draft(s);
  const g = viewOfGroup(n, groupId)!.groups[groupId];
  if (locked) g.locked = true;
  else delete g.locked;
  return n;
}

/** 그룹을 초점으로(빈 그룹 포함). */
export function focusGroup(s: AppState, groupId: string): AppState {
  const w = viewOfGroup(s, groupId);
  if (!w) return s;
  const shown = windowOf(w) !== null || (s.focusPath === w.path && s.center === 'tabs');
  if (shown && s.focusWindow === windowOf(w) && w.focusGroupId === groupId) return s;
  const n = draft(s);
  focusOn(n, viewOfGroup(n, groupId)!, groupId, null);
  return n;
}

/**
 * 탭 끌어 놓기. 'center'는 그 그룹 끝으로, 나머지는 그 그룹의 그쪽에 새 그룹을 두고 그리로 옮긴다.
 * 다른 워크스페이스나 다른 창의 그룹에는 놓지 않는다.
 */
export function dropTab(s: AppState, tabId: string, groupId: string, zone: Zone): AppState {
  const place = findTab(s, tabId);
  const w = viewOfGroup(s, groupId);
  if (!place || !w || w.path !== place.path || windowOf(w) !== place.window) return s;
  if (zone === 'center') return place.groupId === groupId ? focusTab(s, tabId) : moveTab(s, tabId, groupId, w.groups[groupId].tabs.length);
  if (place.groupId === groupId && w.groups[groupId].tabs.length === 1) return s;
  const split = splitGroup(s, groupId, zone === 'left' || zone === 'right' ? 'row' : 'column', '', zone === 'left' || zone === 'up');
  return moveTab(split, tabId, viewAt(split, place)!.focusGroupId, 0);
}

/** 분할선 끌기. sizes는 그 줄의 칸 비율이다. at은 그 줄을 찾는 칸 번호 목록이다. */
export function resizeLayout(s: AppState, view: ViewRef, at: number[], sizes: number[]): AppState {
  const n = draft(s);
  const w = viewAt(n, view);
  if (!w) return s;
  let node = w.layout;
  for (const i of at) {
    if ('group' in node) return s;
    node = node.children[i];
  }
  if ('group' in node || node.sizes.length !== sizes.length) return s;
  node.sizes = sizes;
  return n;
}

/** 탭바 없이 가운데 전체를 쓰는 화면. 닫으면 직전 화면으로 돌아간다(closeScreen). */
const FULL_SCREENS: ReadonlySet<Center> = new Set(['context', 'memory', 'graph', 'attachments', 'settings']);

/** 가운데를 `center`로 바꾼다. 전체 화면으로 들어갈 때만 `from`(바꾸기 전 화면)을 돌아갈 곳으로 적는다. 전체 화면끼리 옮기면 처음 적은 곳을 유지한다. */
function enterCenter(n: AppState, center: Center, from: Center): void {
  toMain(n);
  if (!FULL_SCREENS.has(center)) n.returnCenter = null;
  else if (!FULL_SCREENS.has(from)) n.returnCenter = from;
  n.center = center;
}

export function setCenter(s: AppState, center: Center): AppState {
  const n = draft(s);
  enterCenter(n, center, s.center);
  settleCenter(n);
  return n;
}

/**
 * 전체 화면을 닫는다. 적어 둔 직전 화면으로 돌아간다. 돌아갈 곳이 없거나 탭 화면·홈인데 열린 워크스페이스가 없으면,
 * 워크스페이스가 있으면 탭 화면, 없으면 새 세션 화면이다.
 */
export function closeScreen(s: AppState): AppState {
  const n = draft(s);
  const hasWorkspace = s.workspaces.length > 0;
  const back = s.returnCenter;
  const usable = back !== null && !((back === 'tabs' || back === 'home') && !hasWorkspace);
  n.center = usable ? back : hasWorkspace ? 'tabs' : 'new-session';
  n.returnCenter = null;
  return n;
}

export function setRightPanel(s: AppState, patch: Partial<AppState['rightPanel']>): AppState {
  const n = draft(s);
  Object.assign(n.rightPanel, patch);
  n.rightPanel.width = Math.round(Math.max(RIGHT_MIN_WIDTH, Math.min(RIGHT_MAX_WIDTH, n.rightPanel.width)));
  return n;
}

export function setLeft(s: AppState, patch: Partial<AppState['left']>): AppState {
  const n = draft(s);
  Object.assign(n.left, patch);
  n.left.width = clampLeft(n.left.width);
  return n;
}

/**
 * 창 폭 안에 양옆 패널과 가운데 최소 폭(400)이 들게 패널 폭을 줄인다. 넘치면 지금 끄는 쪽(dragging)을 먼저, 그다음 오른쪽,
 * 왼쪽 순으로 각자 최소값까지 줄인다. 닫힌 패널은 셈에 넣지 않는다.
 */
export function fitPanels(s: AppState, windowWidth: number, dragging?: 'left' | 'right'): AppState {
  const used = (s.left.open ? s.left.width : 0) + (s.rightPanel.open ? s.rightPanel.width : 0);
  let over = used + CENTER_MIN_WIDTH - windowWidth;
  if (over <= 0) return s;
  const n = draft(s);
  const cut = (side: 'left' | 'right') => {
    if (over <= 0) return;
    const panel = side === 'left' ? n.left : n.rightPanel;
    if (!panel.open) return;
    const d = Math.min(over, panel.width - (side === 'left' ? LEFT_MIN_WIDTH : RIGHT_MIN_WIDTH));
    if (d <= 0) return;
    panel.width -= d;
    over -= d;
  };
  if (dragging) cut(dragging);
  cut('right');
  cut('left');
  return n;
}

const clampLeft = (w: number) => Math.round(Math.max(LEFT_MIN_WIDTH, Math.min(LEFT_MAX_WIDTH, w)));

// ─── 화면 사이를 잇는 동작 ───

export function sessionTab(item: SessionListItem): Tab {
  return {
    id: newId('t'),
    kind: item.kind === 'shell' || item.model === null ? 'terminal' : 'session',
    title: sessionTitle(item),
    data: { sessionId: item.sessionId },
  };
}

/**
 * 세션 탭을 연다. 그 세션의 워크스페이스를 state.sessions에서 못 찾으면 그대로 둔다(store가 목록을 다시 받아 다시 부른다).
 * `beside`면 새로 여는 탭을 옆 칸에 둔다(이미 열린 탭은 옮기지 않는다).
 */
export function openSessionTab(s: AppState, sessionId: string, opts: { focus: boolean; beside?: boolean }): AppState {
  const open = findSessionTab(s, sessionId);
  if (open) return opts.focus ? focusTab(s, open.tab.id) : s;
  const path = workspaceOfSession(s, sessionId);
  if (path === null) return s;
  const item = s.sessions[path].find((i) => i.sessionId === sessionId)!;
  if (!opts.beside) return openTab(s, path, sessionTab(item), { focus: opts.focus });
  const { state, groupId } = besideGroup(s, path);
  return openTab(state, path, sessionTab(item), { groupId, focus: opts.focus });
}

/** pending 데이터로 세션(셸이면 터미널) 탭을 연다. 세션 탭이 크기를 재서 session.create를 부르고 { sessionId }로 바꾼다. */
export function startSession(s: AppState, workspacePath: string, pending: PendingSession, tabId: string = newId('t'), groupId?: string): AppState {
  const shell = 'shell' in pending;
  const tab: Tab = {
    id: tabId,
    kind: shell ? 'terminal' : 'session',
    title: shell ? 'Terminal' : harnessName(pending.harness),
    data: { pending },
  };
  return openTab(s, workspacePath, tab, { groupId, focus: true });
}

/** 파일·경로가 든 워크스페이스. 어느 워크스페이스 안도 아니면 초점이 있는 창의 워크스페이스. */
function workspaceFor(s: AppState, filePath: string): string | null {
  const inside = s.workspaces
    .filter((w) => containsPath(w.path, filePath))
    .sort((a, b) => b.path.length - a.path.length)[0];
  return inside?.path ?? activePath(s) ?? s.workspaces[0]?.path ?? null;
}

/** 옆 칸: 초점 그룹 다음 그룹. 없거나 잠겼으면 초점 그룹 오른쪽을 새로 나눈 빈 그룹. */
function besideGroup(s: AppState, path: string): { state: AppState; groupId: string } {
  const w = viewFor(s, path)!;
  const order = groupOrder(w.layout);
  const next = order[order.indexOf(w.focusGroupId) + 1];
  if (next && !w.groups[next].locked) return { state: s, groupId: next };
  const split = splitGroup(s, w.focusGroupId, 'row', '');
  return { state: split, groupId: viewFor(split, path)!.focusGroupId };
}

function openOrFocus(s: AppState, path: string, tab: Tab, same: (t: Tab) => boolean, opts: { beside?: boolean; groupId?: string }): AppState {
  const ws = findWorkspace(s, path);
  // 여는 창에서 먼저 찾고, 없으면 그 워크스페이스의 다른 창에서 찾는다.
  const here = viewFor(s, path);
  const others = allViews(s).filter((v) => v.path === path && v !== here);
  const t = [here, ...others].flatMap((v) => (v ? tabsOf(v) : [])).find((x) => x.kind === tab.kind && same(x));
  if (t) {
    const focused = focusTab(s, t.id);
    const n = focused === s ? draft(s) : focused;
    // 이미 열린 탭이면 데이터(줄 번호 등)만 새로 준다.
    const place = findTab(n, t.id)!;
    viewAt(n, place)!.groups[place.groupId].tabs[place.index].data = structuredClone(tab.data);
    return n;
  }
  let n = ws ? s : openWorkspace(s, path);
  let groupId = opts.groupId;
  if (opts.beside) ({ state: n, groupId } = besideGroup(n, path));
  return openTab(n, path, tab, { groupId, focus: true });
}

/** `groupId`를 주면 그 칸에서 연다(그 자리에서 바꿀 때). 이미 열린 탭이 있으면 그 탭으로 간다. */
export function openFileTab(s: AppState, filePath: string, opts: { line?: number; beside?: boolean; groupId?: string } = {}): AppState {
  const path = viewOfGroup(s, opts.groupId ?? '')?.path ?? workspaceFor(s, filePath);
  if (path === null) return s;
  const tab: Tab = {
    id: newId('t'),
    kind: 'editor',
    title: basename(filePath),
    data: opts.line === undefined ? { path: filePath } : { path: filePath, line: opts.line },
  };
  return openOrFocus(s, path, tab, (t) => samePath((t.data as { path?: string }).path ?? '', filePath), opts);
}

/**
 * 끌어 놓은 파일을 그 칸(`groupId`)에 편집기 탭으로 연다. `zone`이 가장자리면 탭 끌기처럼 그쪽으로 칸을 나눠 연다(spec/02 6.3절
 * 파일 끌어 놓기). VS Code처럼 다른 칸에 같은 파일이 열려 있어도 놓은 칸에 연다.
 */
export function openFileTabIn(s: AppState, filePath: string, groupId: string, zone: Zone): AppState {
  const w = viewOfGroup(s, groupId);
  if (!w) return s;
  const same = w.groups[groupId].tabs.find((t) => t.kind === 'editor' && samePath((t.data as { path?: string }).path ?? '', filePath));
  const tab: Tab = same ?? { id: newId('t'), kind: 'editor', title: basename(filePath), data: { path: filePath } };
  const n = same ? focusTab(s, same.id) : openTab(s, w.path, tab, { groupId });
  return zone === 'center' ? n : dropTab(n, tab.id, groupId, zone);
}

/**
 * 파일·폴더 이름이 바뀌었다(파일 패널). 그 경로나 그 아래 파일을 연 편집기 탭의 경로와 제목을 따라 바꾼다(VS Code와 같음).
 */
export function renameFileTabs(s: AppState, from: string, to: string): AppState {
  const moved = (p: string) => samePath(from, p) ? to : containsPath(from, p) ? joinRef(to, relativeTo(from, p)) : null;
  let n: AppState | null = null;
  for (const [wi, w] of allViews(s).entries()) {
    for (const [gid, g] of Object.entries(w.groups)) {
      g.tabs.forEach((tab, ti) => {
        const path = tab.kind === 'editor' ? (tab.data as { path?: unknown }).path : undefined;
        const next = typeof path === 'string' ? moved(path) : null;
        if (next === null) return;
        n ??= draft(s);
        const target = allViews(n)[wi].groups[gid].tabs[ti];
        target.data = { ...(target.data as object), path: next };
        target.title = basename(next);
      });
    }
  }
  if (s.sourceFiles.some((p) => moved(p) !== null)) {
    n ??= draft(s);
    n.sourceFiles = [...new Set(s.sourceFiles.map((p) => moved(p) ?? p))];
  }
  return n ?? s;
}

/** 표로 여는 파일을 마지막에 원문으로 봤는지 기억한다(spec/02 6.3절). */
export function setSourceView(s: AppState, path: string, on: boolean): AppState {
  if (s.sourceFiles.includes(path) === on) return s;
  return { ...s, sourceFiles: on ? [...s.sourceFiles, path] : s.sourceFiles.filter((p) => p !== path) };
}

export function openDiffTab(s: AppState, src: DiffSource, opts: { beside?: boolean } = {}): AppState {
  const path = workspaceFor(s, src.cwd);
  if (path === null) return s;
  const tab: Tab = { id: newId('t'), kind: 'diff', title: basename(src.path), data: src };
  const key = JSON.stringify(src);
  return openOrFocus(s, path, tab, (t) => JSON.stringify(t.data) === key, opts);
}

export function openContext(s: AppState, path: string, doc?: ContextDoc): AppState {
  const n = findWorkspace(s, path) ? draft(s) : openWorkspace(s, path);
  n.focusPath = path;
  n.contextTarget = doc ?? null;
  enterCenter(n, 'context', s.center);
  return n;
}

/** 새 작성을 연다. 폴더는 넘긴 경로로 정하고, 없으면 초점 워크스페이스를 따르게 앞서 고른 폴더를 비운다. */
export function openNewSession(s: AppState, d?: NewSessionDraft): AppState {
  const n = draft(s);
  toMain(n);
  n.newSessionDraft = d ?? null;
  n.newSessionFolder = d?.workspacePath ?? null;
  n.center = 'new-session';
  return n;
}

/** 새 세션 화면이 넘겨받은 내용을 다 채웠다. 고른 폴더는 그대로 둔다. */
export function clearNewSessionDraft(s: AppState): AppState {
  if (s.newSessionDraft === null) return s;
  const n = draft(s);
  n.newSessionDraft = null;
  return n;
}

/** 새 세션 화면이 고른 폴더. 오른쪽 파일 패널이 center가 new-session일 때 따른다. */
export function setNewSessionFolder(s: AppState, path: string | null): AppState {
  if (s.newSessionFolder === path) return s;
  const n = draft(s);
  n.newSessionFolder = path;
  return n;
}

// ─── 저장과 복원 ───

const FORMAT = 1;

interface SavedTab {
  id: string;
  kind: string;
  title: string;
  data: unknown;
}

function serializeArea(w: TabArea): Record<string, unknown> {
  return {
    layout: w.layout,
    focusGroupId: w.focusGroupId,
    ...(w.recentGroupIds ? { recentGroupIds: w.recentGroupIds } : {}),
    groups: Object.values(w.groups).map((g) => ({
      id: g.id,
      activeTabId: g.activeTabId,
      ...(g.locked ? { locked: true } : {}),
      tabs: g.tabs.flatMap((t): SavedTab[] => {
        const kind = getTabKind(t.kind);
        return kind ? [{ id: t.id, kind: t.kind, title: t.title, data: kind.serialize(t.data as never) }] : [];
      }),
    })),
  };
}

/** window-state.json의 내용. 탭 데이터는 종류마다 serialize한 것이고, 종류를 모르는 탭은 싣지 않는다. */
export function serialize(s: AppState): Record<string, unknown> {
  return {
    format: FORMAT,
    workspaces: s.workspaces.map((w) => ({ path: w.path, workspaceId: w.workspaceId, title: w.title, ...serializeArea(w) })),
    windows: s.windows.map((w) => ({ id: w.id, path: w.path, bounds: w.bounds, ...serializeArea(w) })),
    listed: s.listed,
    parked: Object.entries(s.parked).map(([path, p]) => ({ path, title: p.title, workspaceId: p.workspaceId })),
    opened: s.opened,
    focusPath: s.focusPath,
    sideBySide: s.sideBySide,
    splitSizes: s.splitSizes,
    rightPanel: s.rightPanel,
    left: s.left,
    sourceFiles: s.sourceFiles,
    // 탭 화면을 보다가 끝냈는가. 다음에 열 때 그 탭 화면으로 연다(VS Code). 그 밖의 화면은 새 세션 화면으로 연다.
    onTabs: s.center === 'tabs',
  };
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);

function restoreBounds(raw: unknown): WindowBounds | null {
  if (!isObj(raw)) return null;
  const { x, y, width, height } = raw;
  const ok = [x, y, width, height].every((v) => typeof v === 'number' && Number.isFinite(v)) && (width as number) > 0 && (height as number) > 0;
  return ok ? ({ x, y, width, height } as WindowBounds) : null;
}

/** serializeArea의 결과를 되살린다. `keep`이 거짓인 탭은 버린다. 칸 목록이 없으면 null. */
function restoreArea(raw: Record<string, unknown>, keep: (tab: Tab) => boolean = () => true): TabArea | null {
  if (!Array.isArray(raw.groups)) return null;
  const groups: Record<string, Group> = {};
  // 저장된 탭을 모두 되살리지 못해 비게 된 그룹. 사용자가 만든 빈 분할(저장 때부터 빈 그룹)은 그대로 둔다.
  const lost = new Set<string>();
  // 저장할 때 세션 탭이 있던 칸.
  const hadSession: string[] = [];
  for (const g of raw.groups) {
    if (!isObj(g) || typeof g.id !== 'string' || !Array.isArray(g.tabs)) continue;
    const tabs: Tab[] = [];
    for (const t of g.tabs) {
      if (!isObj(t) || typeof t.id !== 'string' || typeof t.kind !== 'string') continue;
      const kind = getTabKind(t.kind);
      const data = kind?.restore(t.data) ?? null;
      if (data === null) continue;
      const tab = { id: t.id, kind: t.kind, title: typeof t.title === 'string' ? t.title : '', data };
      if (keep(tab)) tabs.push(tab);
    }
    const activeTabId = tabs.some((t) => t.id === g.activeTabId) ? (g.activeTabId as string) : (tabs[0]?.id ?? null);
    groups[g.id] = { id: g.id, tabs, activeTabId, ...(g.locked === true ? { locked: true } : {}) };
    if (g.tabs.some((t) => isObj(t) && t.kind === 'session')) hadSession.push(g.id);
    if (tabs.length === 0 && g.tabs.length > 0) lost.add(g.id);
  }
  // 세션 탭을 하나도 되살리지 못하면 그 칸의 잠금을 푼다(세션 탭이 모두 닫힌 것과 같다).
  if (!Object.values(groups).some(holdsSession)) for (const id of hadSession) delete groups[id].locked;
  const area: TabArea = {
    groups,
    layout: raw.layout as Layout,
    focusGroupId: typeof raw.focusGroupId === 'string' ? raw.focusGroupId : '',
    ...(Array.isArray(raw.recentGroupIds)
      ? { recentGroupIds: raw.recentGroupIds.filter((id): id is string => typeof id === 'string' && id in groups) }
      : {}),
  };
  return repairArea(area, lost);
}

/**
 * serialize의 결과를 되살린다. 형식이 틀린 칸은 기본값, 되살릴 수 없는 탭(모르는 종류, restore가 null)은 버리고,
 * 그래서 빈 그룹은 이웃에 합친다. 가운데는 홈이다(열린 워크스페이스가 없으면 새 세션).
 */
export function restore(json: unknown): AppState {
  const n = initialState();
  if (!isObj(json) || json.format !== FORMAT || !Array.isArray(json.workspaces)) return n;
  for (const raw of json.workspaces) {
    if (!isObj(raw) || typeof raw.path !== 'string') continue;
    if (findWorkspace(n, raw.path)) continue;
    const area = restoreArea(raw);
    if (!area) continue;
    n.workspaces.push({
      path: readRef(raw.path),
      workspaceId: typeof raw.workspaceId === 'string' ? raw.workspaceId : null,
      title: typeof raw.title === 'string' ? raw.title : basename(raw.path),
      ...area,
    });
  }
  // 새 창. 이 기능이 없던 때의 저장본에는 없다. 한 탭이나 한 세션이 두 창에 있으면 앞의 것만 남긴다.
  for (const raw of Array.isArray(json.windows) ? json.windows : []) {
    if (!isObj(raw) || typeof raw.id !== 'string' || typeof raw.path !== 'string') continue;
    const workspace = findWorkspace(n, raw.path);
    if (!workspace || n.windows.some((w) => w.id === raw.id)) continue;
    const area = restoreArea(raw, (tab) => !findTab(n, tab.id) && !findSessionTab(n, sessionIdOf(tab) ?? ''));
    if (area && tabsOf(area).length > 0) n.windows.push({ id: raw.id, path: workspace.path, bounds: restoreBounds(raw.bounds), ...area });
  }
  if (Array.isArray(json.parked)) {
    for (const raw of json.parked) {
      if (!isObj(raw) || typeof raw.path !== 'string' || findWorkspace(n, raw.path) || readRef(raw.path) in n.parked) continue;
      n.parked[readRef(raw.path)] = {
        title: typeof raw.title === 'string' ? raw.title : basename(raw.path),
        workspaceId: typeof raw.workspaceId === 'string' ? raw.workspaceId : null,
      };
    }
  }
  if (isObj(json.opened)) {
    for (const [path, at] of Object.entries(json.opened)) if (typeof at === 'string' && known0(n, readRef(path))) n.opened[readRef(path)] = at;
  }
  // 왼쪽 목록 순서: 저장된 순서에서 아는 경로만, 빠진 워크스페이스는 뒤에 붙인다(옛 저장본은 윗단 탭 순서).
  const known = new Set([...n.workspaces.map((w) => w.path), ...Object.keys(n.parked)]);
  const order = Array.isArray(json.listed) ? json.listed.filter((p): p is string => typeof p === 'string').map(readRef).filter((p) => known.has(p)) : [];
  n.listed = [...new Set([...order, ...known])];
  n.focusPath = (typeof json.focusPath === 'string' ? findWorkspace(n, json.focusPath)?.path : undefined) ?? n.workspaces[0]?.path ?? null;
  const group = Array.isArray(json.sideBySide) ? json.sideBySide.map((p) => typeof p === 'string' ? findWorkspace(n, p)?.path : undefined) : null;
  if (Array.isArray(group) && group.length >= 2 && new Set(group).size === group.length && group.every((p) => typeof p === 'string' && findWorkspace(n, p))) {
    n.sideBySide = group as string[];
  }
  // 몫은 합이 1인 양수 목록만 받는다(저장본이 깨졌으면 기본값).
  const sizes = json.splitSizes;
  if (
    Array.isArray(sizes) &&
    sizes.length >= 2 &&
    sizes.every((x) => typeof x === 'number' && Number.isFinite(x) && x > 0) &&
    Math.abs((sizes as number[]).reduce((a, b) => a + b, 0) - 1) < 1e-6
  ) {
    n.splitSizes = sizes as number[];
  }
  if (isObj(json.rightPanel)) {
    const r = json.rightPanel;
    if (typeof r.open === 'boolean') n.rightPanel.open = r.open;
    if (r.side === 'files' || r.side === 'git' || r.side === 'github') n.rightPanel.side = r.side;
    if (typeof r.width === 'number') n.rightPanel.width = Math.max(RIGHT_MIN_WIDTH, Math.min(RIGHT_MAX_WIDTH, r.width));
  }
  if (isObj(json.left)) {
    const l = json.left;
    if (typeof l.open === 'boolean') n.left.open = l.open;
    if (typeof l.width === 'number' && Number.isFinite(l.width)) n.left.width = clampLeft(l.width);
    if (typeof l.listOpen === 'boolean') n.left.listOpen = l.listOpen;
    if (typeof l.recentOpen === 'boolean') n.left.recentOpen = l.recentOpen;
    if (Array.isArray(l.folded)) n.left.folded = l.folded.filter((p): p is string => typeof p === 'string');
  }
  if (Array.isArray(json.sourceFiles)) n.sourceFiles = json.sourceFiles.filter((p): p is string => typeof p === 'string');
  // 탭 화면에서 끝냈고 되살린 워크스페이스가 있으면 그 탭 화면, 아니면 새 세션 화면이다(spec/02 6.1절).
  n.center = json.onTabs === true && n.focusPath !== null ? 'tabs' : 'new-session';
  return n;
}

/** 복원한 상태가 아는 워크스페이스(탭이 열렸거나 목록에만 남은 것). */
const known0 = (s: AppState, path: string) => findWorkspace(s, path) !== null || path in s.parked;

/** 배치가 그룹 표와 맞지 않거나, 탭을 버려 빈 그룹(lost)이 생겼으면 고친다. */
function repairArea(w: TabArea, lost: ReadonlySet<string>): TabArea {
  const valid = (l: unknown): l is Layout =>
    isObj(l) &&
    (typeof l.group === 'string'
      ? l.group in w.groups
      : (l.dir === 'row' || l.dir === 'column') &&
        Array.isArray(l.children) &&
        Array.isArray(l.sizes) &&
        l.children.length === l.sizes.length &&
        l.children.length >= 2 &&
        l.children.every(valid));
  const used = valid(w.layout) ? groupOrder(w.layout) : [];
  if (used.length === 0 || new Set(used).size !== used.length) {
    // 배치를 믿을 수 없으면 탭을 첫 그룹 하나에 모은다.
    const g = emptyGroup();
    g.tabs = Object.values(w.groups).flatMap((x) => x.tabs);
    g.activeTabId = g.tabs[0]?.id ?? null;
    return { ...w, groups: { [g.id]: g }, layout: { group: g.id }, focusGroupId: g.id };
  }
  const groups: Record<string, Group> = {};
  for (const id of used) groups[id] = w.groups[id];
  let next: TabArea = { ...w, groups, focusGroupId: used.includes(w.focusGroupId) ? w.focusGroupId : used[0] };
  for (const id of used) if (lost.has(id)) removeEmptyGroup(next, id);
  next = { ...next };
  return next;
}
