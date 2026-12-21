// 왼쪽 세션 목록이 그릴 줄을 계산한다(spec/02 2.1·6.1절). 순수 함수다.
// 고르기·정렬·서브 묶기·상태 모으기는 익스텐션 sessionTreeModel과 같은 규칙이다.
import type { Harness, SessionActivity, SessionListItem } from '@agentbridge/ui/protocol';
import { sessionTitle } from '../state/actions';

/** 워크스페이스마다 처음 보이는 메인 세션 수. 넘는 것은 '더 보기'로 펼친다(다시 접지 않는다). */
export const MAIN_LIMIT = 6;

export interface SessionEntry {
  sessionId: string;
  harness: Harness;
  name: string;
  lastActiveAt: string;
  open: boolean;
  parentSessionId?: string;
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

export type Row =
  | { type: 'main'; entry: SessionEntry; activity: SessionActivity; subCount: number }
  | { type: 'sub'; entry: SessionEntry; activity: SessionActivity }
  | { type: 'more' };

/**
 * 한 워크스페이스의 줄. 부모가 이 워크스페이스에 없는 서브(고아)는 메인 줄로 올린다.
 * `showAll`이면 메인을 모두, 아니면 MAIN_LIMIT개와 '더 보기'. `expanded`에 든 메인 아래에 서브 줄을 둔다.
 */
export function buildRows(entries: readonly SessionEntry[], showAll: boolean, expanded: ReadonlySet<string>): Row[] {
  const ids = new Set(entries.map((e) => e.sessionId));
  const isSub = (e: SessionEntry) =>
    e.parentSessionId !== undefined && e.parentSessionId !== e.sessionId && ids.has(e.parentSessionId);
  const mains = entries.filter((e) => !isSub(e));
  const shown = showAll ? mains : mains.slice(0, MAIN_LIMIT);
  const rows: Row[] = [];
  for (const m of shown) {
    const subs = entries.filter((e) => isSub(e) && e.parentSessionId === m.sessionId);
    rows.push({
      type: 'main',
      entry: m,
      activity: aggregate(
        visibleActivity(m),
        subs.map((s) => visibleActivity(s)),
      ),
      subCount: subs.length,
    });
    if (expanded.has(m.sessionId)) for (const s of subs) rows.push({ type: 'sub', entry: s, activity: visibleActivity(s) });
  }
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

/** '최근' 묶음에 보이는 세션 수. */
export const RECENT_LIMIT = 8;

/**
 * 모든 워크스페이스의 메인 세션을 마지막 활동이 늦은 것부터 RECENT_LIMIT개. 서브(부모가 같은 워크스페이스 목록에 있는 세션)는 뺀다.
 */
export function recentSessions(lists: readonly { path: string; entries: readonly SessionEntry[] }[]): { path: string; entry: SessionEntry }[] {
  return lists
    .flatMap(({ path, entries }) => {
      const ids = new Set(entries.map((e) => e.sessionId));
      const isSub = (e: SessionEntry) => e.parentSessionId !== undefined && e.parentSessionId !== e.sessionId && ids.has(e.parentSessionId);
      return entries.filter((e) => !isSub(e)).map((entry) => ({ path, entry }));
    })
    .sort((a, b) => b.entry.lastActiveAt.localeCompare(a.entry.lastActiveAt))
    .slice(0, RECENT_LIMIT);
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
