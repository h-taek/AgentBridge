// 탭 자리 판정 — 새 세션 탭을 열 칸과 잠금·해제(spec/02 2.8절), 닫기 취소 뒤 되살리기(2.2절).
//
// 판정만 여기 두고, 자리를 기록하고 IDE 명령을 보내는 자리는 chatPanel에 둔다.

interface TabSnapshot<U = unknown> {
  label: string;
  /** Ergane 세션 탭인가 (`ergane.chat`). */
  chat: boolean;
  /** 그 칸에서 지금 보이는 앞 탭인가. */
  active?: boolean;
  /** 파일 탭이면 그 파일의 URI. 파일이 아니면 없다. */
  fileUri?: U;
}

// tabGroups.all을 그대로 옮긴 것. 그룹 순서가 곧 컬럼 순서다.
export interface GroupSnapshot<U = unknown> {
  column: number | undefined;
  active?: boolean;
  tabs: TabSnapshot<U>[];
}

export interface Spot {
  column: number;
  // 그룹 안 순서. 채팅이 아닌 탭까지 센다 — moveActiveEditor가 그렇게 센다.
  index: number;
  // 그룹의 유일한 탭이면 닫힐 때 그룹째 사라진다.
  alone: boolean;
}

export interface Place extends Spot {
  // vscode.getEditorLayout 결과 그대로. setEditorLayout에 다시 넘긴다.
  layout: unknown;
  groupCount: number;
}

export type RestorePlan =
  // 그룹째 사라졌다. 이웃 그룹 옆에 빈 그룹을 끼우고 레이아웃을 되돌린 뒤 그 컬럼에 연다.
  // setEditorLayout만 부르면 새 그룹이 맨 끝에 붙어 가운데·맨 왼쪽 그룹이 옆 그룹과 합쳐진다.
  | { kind: 'insert'; neighbor: number; side: 'left' | 'right'; column: number; layout: unknown }
  // 그룹이 남아 있다. 레이아웃은 건드리지 않고 그 그룹의 같은 순서에 연다.
  | { kind: 'join'; column: number; index: number }
  // 기록이 없거나 이웃 그룹에 포커스를 줄 명령이 없다. 원래 규칙으로 연다.
  | { kind: 'fallback' };

// 그룹 포커스 명령이 여덟째까지라 그 너머 자리는 다루지 않는다.
const MAX_RESTORE_COLUMN = 8;

// 제목으로 찾는다. 같은 제목의 채팅 탭이 둘이면 앞의 것을 고른다.
export function locate(groups: GroupSnapshot[], label: string): Spot | undefined {
  for (const g of groups) {
    const index = g.tabs.findIndex((t) => t.chat && t.label === label);
    if (index >= 0 && g.column !== undefined) {
      return { column: g.column, index, alone: g.tabs.length === 1 };
    }
  }
  return undefined;
}

export function sameSpot(a: Spot | undefined, b: Spot | undefined): boolean {
  return !!a && !!b && a.column === b.column && a.index === b.index && a.alone === b.alone;
}

export function planRestore(place: Place | undefined, groupCount: number): RestorePlan {
  if (!place || place.column > MAX_RESTORE_COLUMN) return { kind: 'fallback' };
  if (place.alone && groupCount < place.groupCount) {
    return place.column === 1
      ? { kind: 'insert', neighbor: 1, side: 'left', column: 1, layout: place.layout }
      : { kind: 'insert', neighbor: place.column - 1, side: 'right', column: place.column, layout: place.layout };
  }
  return { kind: 'join', column: place.column, index: place.index };
}

// ─── 새 탭을 열 칸과 잠금·해제(spec/02 2.8절) ─────────────────────────
//
// 메인·서브를 가리지 않고 한 칸에 모은다:
//   1. Ergane 탭만 있는 칸(활성 칸 → 번호가 가장 작은 칸) → Ergane 탭이 섞인 칸(같은 순서). 잠금은 건드리지 않는다.
//   2. Ergane 탭이 없고 빈 칸 하나뿐이면 그 칸에 열고 잠근다.
//   3. 둘 다 아니면 오른쪽(설정이 down이면 아래)에 새 칸을 만들어 열고 잠근다.

export type PlacePick =
  | { kind: 'join'; column: number; lock: boolean }
  | { kind: 'new'; direction: 'right' | 'down' };

function pickColumn(candidates: (GroupSnapshot & { column: number })[]): number {
  const active = candidates.find((g) => g.active);
  if (active) return active.column;
  return candidates.reduce((a, b) => (a.column <= b.column ? a : b)).column;
}

export function pickGroup(
  groups: readonly GroupSnapshot[],
  sideDirection: 'right' | 'down' = 'right',
): PlacePick {
  const valid = groups.filter((g): g is GroupSnapshot & { column: number } => g.column !== undefined);
  const pure = valid.filter((g) => g.tabs.length > 0 && g.tabs.every((t) => t.chat));
  if (pure.length > 0) return { kind: 'join', column: pickColumn(pure), lock: false };
  const mixed = valid.filter((g) => g.tabs.some((t) => t.chat));
  if (mixed.length > 0) return { kind: 'join', column: pickColumn(mixed), lock: false };
  if (groups.length === 0) return { kind: 'join', column: 1, lock: true };
  if (groups.length === 1 && valid.length === 1 && valid[0].tabs.length === 0) {
    return { kind: 'join', column: valid[0].column, lock: true };
  }
  return { kind: 'new', direction: sideDirection };
}

export type UnlockPlan<U = unknown> =
  | { kind: 'none' }
  | { kind: 'unlock-active' }
  | { kind: 'unlock-uri'; uri: U };

/**
 * Ergane 탭이 닫힌 뒤 잠금을 풀지 판정한다(spec/02 2.8절):
 *   - 마지막 탭까지 닫혀 빈 칸 하나만 남았으면 그 활성 칸의 잠금을 푼다.
 *   - 닫힌 칸에 Ergane 탭이 더 없고 파일 탭만 남았으며, 모든 칸의 앞 탭이 파일이면 그 파일 URI로 잠금을 푼다.
 */
export function planUnlock<U>(
  groups: readonly GroupSnapshot<U>[],
  closedColumn: number | undefined,
): UnlockPlan<U> {
  if (groups.length === 1 && groups[0].tabs.length === 0) {
    return { kind: 'unlock-active' };
  }
  if (closedColumn === undefined) return { kind: 'none' };
  const group = groups.find((g) => g.column === closedColumn);
  if (!group || group.tabs.length === 0) return { kind: 'none' };
  if (!group.tabs.every((t) => !t.chat && t.fileUri !== undefined)) return { kind: 'none' };
  const allShowingFiles = groups.every((g) => {
    const front = g.tabs.find((t) => t.active);
    return front !== undefined && !front.chat && front.fileUri !== undefined;
  });
  if (!allShowingFiles) return { kind: 'none' };
  const front = group.tabs.find((t) => t.active) ?? group.tabs[0];
  return { kind: 'unlock-uri', uri: front.fileUri! };
}
