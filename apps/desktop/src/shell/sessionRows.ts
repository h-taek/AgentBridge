// 왼쪽 세션 목록이 그릴 줄을 계산한다(spec/02 2.1·6.1절). 순수 함수다.
// 고르기·정렬·서브 묶기·상태 모으기는 익스텐션 sessionTreeModel과 같은 규칙이다.
import type { Harness, SessionActivity, SessionListItem } from '@ergane/ui/protocol';
import { sessionTitle } from '../state/actions';

/** 워크스페이스마다 처음 보이는 메인 세션 수. 넘는 것은 '더 보기'로 펼친다(다시 접지 않는다). */
export const MAIN_LIMIT = 6;
/** 서브 목록에 처음 보이는 수와 '더 보기'로 더 여는 수. */
export const SUB_LIMIT = 6;
export const SUB_MORE = 10;

export interface SessionEntry {
  sessionId: string;
  harness: Harness;
  name: string;
  lastActiveAt: string;
  open: boolean;
  parentSessionId?: string;
  /** 고정한 시각. 메인 세션에만 있다. */
  pinnedAt?: string;
  activity: SessionActivity;
}

/** 셸 세션과 정리된 서브는 빼고, 열린 것 먼저, 그 안에서 최근 대화 순. */
export function toEntries(items: readonly SessionListItem[]): SessionEntry[] {
  return items
    .filter((s) => s.model !== null && !s.cleanedAt)
    .map((s) => ({
      sessionId: s.sessionId,
      harness: s.model as Harness,
      name: sessionTitle(s),
      lastActiveAt: s.lastChattedAt ?? s.createdAt,
      open: s.closedAt === null,
      parentSessionId: s.parentSessionId,
      pinnedAt: s.pinnedAt,
      activity: s.activity,
    }))
    .sort((a, b) => (a.open !== b.open ? (a.open ? -1 : 1) : b.lastActiveAt.localeCompare(a.lastActiveAt)));
}

const PRIORITY: SessionActivity[] = ['unknown', 'failed', 'running', 'done', 'idle'];
/** 표에 없는 값(새 core가 더한 값)은 가장 낮다. */
const rank = (a: SessionActivity) => (PRIORITY.includes(a) ? PRIORITY.indexOf(a) : PRIORITY.length);

/** 닫힌 세션에는 상태가 없다(남은 신호는 과거의 흔적이다). */
export function visibleActivity(e: SessionEntry): SessionActivity {
  return e.open ? e.activity : 'idle';
}

/** 메인 줄의 값: 자기와 서브들 중 우선순위(모름 > 실패 > 진행 > 완료 > 없음)가 가장 높은 것. */
export function aggregate(self: SessionActivity, children: SessionActivity[]): SessionActivity {
  return children.reduce((best, c) => (rank(c) < rank(best) ? c : best), self);
}

/** 부모 아래로 묶은 세션 하나. */
export interface SessionNode {
  entry: SessionEntry;
  subs: SessionNode[];
}

/** 부모 아래로 묶는다. 부모가 이 목록에 없거나 서로를 부모로 가리키는 세션은 메인으로 올린다. 모든 세션이 한 번씩 나온다. */
export function sessionTree(entries: readonly SessionEntry[]): SessionNode[] {
  const ids = new Set(entries.map((e) => e.sessionId));
  const seen = new Set<string>();
  const grow = (entry: SessionEntry): SessionNode => {
    seen.add(entry.sessionId);
    return { entry, subs: entries.filter((e) => e.parentSessionId === entry.sessionId && !seen.has(e.sessionId)).map(grow) };
  };
  const isMain = (e: SessionEntry) => e.parentSessionId === undefined || e.parentSessionId === e.sessionId || !ids.has(e.parentSessionId);
  const mains = entries.filter(isMain).map(grow);
  for (const e of entries) if (!seen.has(e.sessionId)) mains.push(grow(e));
  return mains;
}

/** 그 아래 세션 전부. */
const below = (n: SessionNode): SessionEntry[] => n.subs.flatMap((s) => [s.entry, ...below(s)]);

/** 그 세션을 지우면 함께 지워지는 서브(아래 전부). */
export function subsBelow(entries: readonly SessionEntry[], sessionId: string): SessionEntry[] {
  const find = (nodes: SessionNode[]): SessionNode | undefined => {
    for (const n of nodes) {
      const hit = n.entry.sessionId === sessionId ? n : find(n.subs);
      if (hit) return hit;
    }
    return undefined;
  };
  const node = find(sessionTree(entries));
  return node ? below(node) : [];
}

export type Row =
  /** `subCount`는 직속 서브 수, `depth`는 메인 0 · 메인의 서브 1 · 오케스트레이터의 서브 2. */
  | { type: 'main' | 'sub'; entry: SessionEntry; activity: SessionActivity; subCount: number; depth: number }
  /** `parent`가 있으면 그 세션의 서브 목록을 더 여는 줄이고, 없으면 메인 목록의 것이다. */
  | { type: 'more'; parent?: string; depth?: number };

/**
 * 한 워크스페이스의 줄. 고정한 메인이 먼저 고정한 것부터 맨 위에 모두 오고, 그 밖의 메인은 `showAll`이면 모두, 아니면 MAIN_LIMIT개와 '더 보기'. `expanded`에 든 세션 아래에 서브 줄을 둔다.
 * 서브는 SUB_LIMIT개와 `expanded`의 값(더 연 수)만큼, 그리고 상태가 있는 것과 `viewed`(보고 있는 탭)인 것을 보이고, 남으면 '더 보기'를 둔다.
 * 줄의 상태는 자기와 그 아래 전부를 모은 값이다.
 */
export function buildRows(
  entries: readonly SessionEntry[],
  showAll: boolean,
  expanded: ReadonlyMap<string, number>,
  viewed: (sessionId: string) => boolean = () => false,
): Row[] {
  const tree = sessionTree(entries);
  const pinned = tree.filter((n) => n.entry.pinnedAt).sort((a, b) => a.entry.pinnedAt!.localeCompare(b.entry.pinnedAt!));
  const mains = tree.filter((n) => !n.entry.pinnedAt);
  const rows: Row[] = [];
  const activity = (n: SessionNode) => aggregate(visibleActivity(n.entry), below(n).map(visibleActivity));
  const alwaysShown = (n: SessionNode) => activity(n) !== 'idle' || [n.entry, ...below(n)].some((e) => viewed(e.sessionId));
  const add = (n: SessionNode, depth: number) => {
    rows.push({ type: depth === 0 ? 'main' : 'sub', entry: n.entry, activity: activity(n), subCount: n.subs.length, depth });
    let extra = expanded.get(n.entry.sessionId);
    if (extra === undefined) return;
    // 더 연 수는 가려진 줄에만 쓴다. 그래야 누를 때마다 그만큼 늘어난다.
    const shown = n.subs.filter((s, i) => i < SUB_LIMIT || alwaysShown(s) || extra!-- > 0);
    for (const s of shown) add(s, depth + 1);
    if (shown.length < n.subs.length) rows.push({ type: 'more', parent: n.entry.sessionId, depth: depth + 1 });
  };
  for (const m of [...pinned, ...(showAll ? mains : mains.slice(0, MAIN_LIMIT))]) add(m, 0);
  if (!showAll && mains.length > MAIN_LIMIT) rows.push({ type: 'more' });
  return rows;
}

/** 마지막 활동부터 지난 시간. 문구 키와 수. */
export function timeAgo(iso: string, now: number): { key: 'now' | 'minutes' | 'hours' | 'days'; n: number } {
  const mins = Math.floor((now - Date.parse(iso)) / 60_000);
  if (!(mins >= 1)) return { key: 'now', n: 0 };
  if (mins < 60) return { key: 'minutes', n: mins };
  const hours = Math.floor(mins / 60);
  if (hours < 24) return { key: 'hours', n: hours };
  return { key: 'days', n: Math.floor(hours / 24) };
}

/** 모든 워크스페이스의 메인 세션을 마지막 활동이 늦은 것부터. 서브는 뺀다. */
export function recentSessions(lists: readonly { path: string; entries: readonly SessionEntry[] }[]): { path: string; entry: SessionEntry }[] {
  return lists
    .flatMap(({ path, entries }) => sessionTree(entries).map(({ entry }) => ({ path, entry })))
    .sort((a, b) => b.entry.lastActiveAt.localeCompare(a.entry.lastActiveAt));
}

/**
 * 왼쪽 '프로젝트' 목록의 순서: 최근에 쓴 것부터. 쓴 때는 그 프로젝트를 연 때(opened)와 세션의 마지막 대화 중 늦은 쪽이다.
 * 둘 다 없는 프로젝트는 뒤로 가고, 같은 때끼리는 목록에 더한 순서를 지킨다.
 */
export function byRecentUse(
  paths: readonly string[],
  opened: Readonly<Record<string, string>>,
  entries: (path: string) => readonly SessionEntry[],
): string[] {
  const used = new Map(
    paths.map((p) => [p, entries(p).reduce((m, e) => (e.lastActiveAt > m ? e.lastActiveAt : m), opened[p] ?? '')]),
  );
  return [...paths].sort((a, b) => used.get(b)!.localeCompare(used.get(a)!));
}
