// 세션 트리 순수 계산부 (0.5.0 W4·W5, B-3) — vscode 모듈에 의존하지 않아 유닛 테스트가 가능하다.
// 부모·자식 분류(고아 승격 포함), 행 종류 판정, 아이콘 키 조립, 부모 행 집계값, 삭제 확인
// 문구 조립을 담는다. TreeItem 생성과 vscode.l10n.t 호출은 sessionTreeView.ts·extension.ts 몫이다.

import type { SessionActivity, SessionListItem } from '@agentbridge/ui/protocol';
import { cliDisplayName, type CliKind } from '../shared/types';

// 목록이 그리는 세션 한 건. core의 session.list 줄(SessionListItem)에서 화면용 이름·시각·열림 여부만 뽑는다.
export interface SessionEntry {
  sessionId: string;
  model: CliKind;
  name: string;
  lastActiveAt: string;
  active: boolean;
  parentSessionId?: string;
  /** 작업 폴더(격리 서브는 worktree). */
  cwd: string;
  activity: SessionActivity;
  lastOpenedAt?: string;
  agentName?: string;
  /** 보드 숨김 */
  boardHiddenAt?: string;
}

/** 셸 세션(model null)은 목록에 없다. 정리된 서브는 뺀다. 열린 것이 먼저, 그 안에서 최근 대화 순. */
export function toSessionEntries(items: readonly SessionListItem[]): SessionEntry[] {
  return items
    .filter((s) => s.model !== null && !s.cleanedAt)
    .map((s): SessionEntry => ({
      sessionId: s.sessionId,
      model: s.model as CliKind,
      name: s.title ?? cliDisplayName(s.model as CliKind),
      lastActiveAt: s.lastChattedAt ?? s.createdAt,
      active: s.closedAt === null,
      parentSessionId: s.parentSessionId,
      cwd: s.cwd,
      activity: s.activity,
      lastOpenedAt: s.lastOpenedAt,
      agentName: s.agentName,
      boardHiddenAt: s.boardHiddenAt,
    }))
    .sort((a, b) => {
      if (a.active !== b.active) return a.active ? -1 : 1;
      return b.lastActiveAt.localeCompare(a.lastActiveAt);
    });
}

const PRIORITY: SessionActivity[] = ['unknown', 'failed', 'running', 'done', 'idle'];
/** 표에 없는 값(새 core가 더한 값)은 가장 낮다. */
const rank = (a: SessionActivity) => (PRIORITY.includes(a) ? PRIORITY.indexOf(a) : PRIORITY.length);

// 부모 행의 값 = 자기 활동과 접힌 자식들 값 중 우선순위가 가장 높은 것.
export function aggregateActivity(self: SessionActivity, children: SessionActivity[]): SessionActivity {
  let best = self;
  for (const child of children) {
    if (rank(child) < rank(best)) best = child;
  }
  return best;
}

export type RowKind = 'session' | 'subsession';

// 실제로 이 워크스페이스 안에 존재하는 부모를 가리키는지. 자기 자신을 부모로 가리키는
// degenerate 레코드는 무한루프를 막기 위해 부모가 없는 것으로 친다.
function hasLiveParent(session: SessionEntry, byId: Map<string, SessionEntry>): boolean {
  if (!session.parentSessionId) return false;
  if (session.parentSessionId === session.sessionId) return false;
  return byId.has(session.parentSessionId);
}

// 행 종류 — 부모가 실제로 존재하면 서브 행, 그 외(부모 없음·고아)는 메인 행이다.
export function rowKindOf(session: SessionEntry, allSessions: SessionEntry[]): RowKind {
  const byId = new Map(allSessions.map((s) => [s.sessionId, s]));
  return hasLiveParent(session, byId) ? 'subsession' : 'session';
}

// 최상위 행 — 부모가 없거나, 부모가 이 워크스페이스에 없는 고아(고아가 화면에서 사라지지 않는다).
export function rootSessions(allSessions: SessionEntry[]): SessionEntry[] {
  const byId = new Map(allSessions.map((s) => [s.sessionId, s]));
  return allSessions.filter((s) => !hasLiveParent(s, byId));
}

// 한 세션의 직속 자식. 자기 자신을 부모로 가리키는 레코드는 자기 자식으로 잡지 않는다 —
// 트리는 2단이라 자식의 자식은 다루지 않으므로 여기서 잡는 것도 직속 한 단뿐이다.
export function childSessions(allSessions: SessionEntry[], parentSessionId: string): SessionEntry[] {
  return allSessions.filter(
    (s) => s.parentSessionId === parentSessionId && s.sessionId !== parentSessionId,
  );
}

// 닫힌 세션에는 상태가 없다. 탭을 닫으면 그 PTY가 죽으므로 진행 중일 수도, 뒤늦게 완료될
// 수도 없다. 세션 폴더에 남은 신호는 과거의 흔적일 뿐이라 그대로 읽으면 도는 중에 닫은
// 세션이 모름으로, 끝나고 닫은 세션이 완료로 남는다. 그래서 표시 전에 여기서 잘라낸다.
// 집계보다 앞에 걸어야 닫힌 자식이 부모 행을 물들이지 않는다.
export function visibleActivity(active: boolean, activity: SessionActivity): SessionActivity {
  return active ? activity : 'idle';
}

// 아이콘 키 — esbuild가 굽는 media/dots/<key> 파일명과 맞춘다. idle은 접미사 없음(기존 파일명 유지).
// 닫힘은 상태를 안 그리므로 조합이 하나다 — 위 규칙이 뚫려도 없는 파일을 가리키지 않게 막는다.
export function iconKey(model: string, closed: boolean, activity: SessionActivity): string {
  if (closed) return `${model}-closed.svg`;
  const suffix = activity === 'idle' ? '' : `-${activity}`;
  return `${model}${suffix}.svg`;
}

// 행의 표시 값. 메인 행은 자기 활동과 접힌 자식들 값을 core aggregateActivity로 모으고,
// 서브 행은 자기 활동을 그대로 쓴다(2단 트리라 더 모을 대상이 없다).
export function rowActivity(
  kind: RowKind,
  selfActivity: SessionActivity,
  childActivities: SessionActivity[],
): SessionActivity {
  if (kind === 'subsession') return selfActivity;
  return aggregateActivity(selfActivity, childActivities);
}

// ─── 삭제 확인 문구 조립 ────────────────────────────────────────────────
//
// 실제 문구(vscode.l10n.t 호출)는 extension.ts에 둔다 — l10n 추출 도구가 리터럴 템플릿을
// 소스에서 정적으로 찾으므로, 여기서는 어떤 값을 채울지만 정한다.
//
// childNames는 kind가 'subsession'이면 항상 빈 배열이다. worktree·브랜치·변경 파일 수 같은
// 서브 삭제 영수증 항목(B-7)은 4~5단계에서 생기므로 이 계획에는 아직 없다 — 자리만 비워 둔다.
export interface DeleteConfirmPlan {
  kind: RowKind;
  childCount: number;
  childNames: string[];
}

export function planDeleteConfirm(rowKind: RowKind, children: SessionEntry[]): DeleteConfirmPlan {
  if (rowKind === 'subsession') return { kind: 'subsession', childCount: 0, childNames: [] };
  return { kind: 'session', childCount: children.length, childNames: children.map((c) => c.name) };
}
