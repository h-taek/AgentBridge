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
// 서브 탭은 서브만 모인 칸에 연다. 없으면 메인 터미널 크기로 메인 칸 옆에 새 칸을 만들고, 칸 둘을
// 들일 만큼 넓지도 높지도 않으면 메인 칸에 탭으로 붙인다. 메인 탭은 서브 칸에 들어가지 않는다.

// 칸 하나의 최소 크기. 새 칸을 만들면 메인 칸이 반으로 나뉜다.
export const PANE_MIN_COLS = 60;
export const PANE_MIN_ROWS = 20;

export interface ColumnGroup {
  column: number | undefined;
  // 탭이 하나 이상이고 전부 AgentBridge 채팅이다.
  allChat: boolean;
  // 이 칸에 열린 채팅 중 메인·서브 수. 채팅인데 아직 우리 패널이 붙지 않은 탭은 어느 쪽에도 안 센다.
  mains: number;
  subs: number;
}

export interface MainSpot {
  column: number;
  // 메인 터미널의 지금 열·행. 웹뷰가 아직 크기를 안 알렸으면 없다.
  cols?: number;
  rows?: number;
}

export type ColumnPick =
  | { kind: 'join'; column: number }
  // 이웃 칸에 포커스를 주고 그 오른쪽·아래에 빈 칸을 끼운다. 새 칸은 이웃 + 1번이다.
  | { kind: 'split'; neighbor: number; direction: 'right' | 'down' }
  // 안 쓰는 칸 번호를 새로 잡는다.
  | { kind: 'new' };

function isSubGroup(g: ColumnGroup): boolean {
  return g.allChat && g.mains === 0 && g.subs > 0;
}

// sub가 거짓이면 main은 보지 않는다. sub인데 main이 없으면 서브를 띄운 메인 탭이 안 열려 있다.
export function pickColumn(groups: ColumnGroup[], sub: boolean, main?: MainSpot): ColumnPick {
  if (sub) {
    const subGroup = groups.find((g) => isSubGroup(g) && g.column !== undefined);
    if (subGroup) return { kind: 'join', column: subGroup.column! };
    if (main) {
      const { column, cols, rows } = main;
      if (column <= MAX_RESTORE_COLUMN && cols !== undefined && rows !== undefined) {
        if (cols >= PANE_MIN_COLS * 2) return { kind: 'split', neighbor: column, direction: 'right' };
        if (rows >= PANE_MIN_ROWS * 2) return { kind: 'split', neighbor: column, direction: 'down' };
      }
      return { kind: 'join', column };
    }
  }
  const chatGroup = groups.find((g) => g.allChat && !isSubGroup(g) && g.column !== undefined);
  if (chatGroup) return { kind: 'join', column: chatGroup.column! };
  return { kind: 'new' };
}
