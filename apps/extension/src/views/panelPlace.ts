// 닫기를 취소한 탭을 닫히기 직전 자리로 되살린다 (0.8.0 spec/02 §2).
//
// 판정만 여기 둔다 — chatPanel은 node-pty를 물고 있어 그대로는 테스트에서 못 부른다(closeConfirm과
// 같은 이유). 자리를 기록하고 IDE 명령을 보내는 자리는 chatPanel에 남는다.

// tabGroups.all을 그대로 옮긴 것. 그룹 순서가 곧 컬럼 순서다.
export interface GroupSnapshot {
  column: number | undefined;
  tabs: { label: string; chat: boolean }[];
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
export const MAX_RESTORE_COLUMN = 8;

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

// ─── 새 탭을 열 칸 (0.10.0 spec/04 §7) ────────────────────────────────
//
// 메인·서브를 가리지 않는 한 규칙이다. 탭 하나가 칸 하나를 차지하도록 편집 영역을 바둑판으로 나눈다:
// 빈 칸 → 맨 오른쪽에 새 세로줄(최소 폭까지) → 줄 수가 가장 적은 세로줄 중 맨 오른쪽 아래(최소
// 높이까지) → 맨 왼쪽 위 칸에 겹치기.

// 칸 하나의 최소 크기(터미널 열·행). research/05.
export const PANE_MIN_COLS = 50;
export const PANE_MIN_ROWS = 30;
// 칸 번호로 다룰 수 있는 칸 수. 칸 포커스 명령이 여덟째까지다.
export const MAX_PANES = 8;

/** 편집 영역 바둑판. columns[i]는 왼쪽에서 i번째 세로줄의 칸 번호(viewColumn)를 위에서 아래 순서로. */
export interface Grid {
  columns: number[][];
  /** 탭이 없는 칸 번호. */
  empty: number[];
}

/** 열린 AgentBridge 탭 하나가 알린 터미널 크기와 그 탭의 칸. 편집 영역 크기를 어림한다. */
export interface PaneMeasure {
  column: number;
  cols: number;
  rows: number;
}

export type TilePick =
  // 그 칸에 탭으로 연다. empty면 빈 칸을 채운 것이다(그 칸은 이 탭만 갖게 된다).
  | { kind: 'join'; column: number; empty: boolean }
  // 이웃 칸에 포커스를 주고 그 오른쪽·아래에 새 칸을 끼운다. 새 칸은 이웃 + 1번이다.
  | { kind: 'split'; neighbor: number; direction: 'right' | 'down' };

interface LayoutNode {
  groups?: LayoutNode[];
}

/**
 * vscode.getEditorLayout 결과를 세로줄 목록으로 바꾼다. 칸 번호는 레이아웃을 깊이 우선으로 훑은
 * 순서다(칸 포커스 명령과 같은 순서). 맨 위가 가로 배치(orientation 0)면 자식 하나가 세로줄 하나,
 * 세로 배치면 전체가 세로줄 하나다. 더 깊이 나뉜 칸은 그 세로줄의 칸으로 펼친다.
 */
export function gridColumns(layout: { orientation?: number; groups?: LayoutNode[] } | undefined): number[][] {
  const groups = layout?.groups ?? [];
  let next = 1;
  const take = (n: LayoutNode): number[] => (n.groups && n.groups.length > 0 ? n.groups.flatMap(take) : [next++]);
  if (groups.length === 0) return [[1]];
  return layout?.orientation === 1 ? [groups.flatMap(take)] : groups.map(take);
}

export function pickTile(grid: Grid, measure?: PaneMeasure): TilePick {
  if (grid.empty.length > 0) return { kind: 'join', column: Math.min(...grid.empty), empty: true };
  const cols = grid.columns.filter((c) => c.length > 0);
  if (cols.length === 0) return { kind: 'join', column: 1, empty: true };
  const first = cols[0][0];
  const overlap: TilePick = { kind: 'join', column: first, empty: false };
  const panes = cols.reduce((n, c) => n + c.length, 0);
  if (panes >= MAX_PANES) return overlap;
  const rightTop = cols[cols.length - 1][0];

  // 편집 영역 크기를 모르면(AgentBridge 탭이 없거나 그 칸을 못 찾으면) 오른쪽에 붙인다.
  const at = measure ? cols.findIndex((c) => c.includes(measure.column)) : -1;
  if (!measure || at < 0) return { kind: 'split', neighbor: rightTop, direction: 'right' };

  // 칸 크기를 고르게 맞추므로 전체 = 한 칸 × 칸 수다.
  const totalCols = measure.cols * cols.length;
  const totalRows = measure.rows * cols[at].length;
  if (Math.floor(totalCols / (cols.length + 1)) >= PANE_MIN_COLS) {
    return { kind: 'split', neighbor: rightTop, direction: 'right' };
  }
  const fewest = Math.min(...cols.map((c) => c.length));
  let target = -1;
  cols.forEach((c, i) => {
    if (c.length === fewest) target = i;
  });
  if (Math.floor(totalRows / (fewest + 1)) >= PANE_MIN_ROWS) {
    const column = cols[target];
    return { kind: 'split', neighbor: column[column.length - 1], direction: 'down' };
  }
  return overlap;
}
