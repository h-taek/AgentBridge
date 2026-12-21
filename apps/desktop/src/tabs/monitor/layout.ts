// 모니터 카드의 칸(타일) 배치(spec/02 6.9절). DOM 없이 두어 시험한다.
// 판은 정사각 칸의 격자다. 카드는 (x, y)에서 가로 w · 세로 h 칸을 차지한다. 사용자가 옮기거나 크기를 바꾼 배치는
// 워크스페이스마다 기억하고(localStorage), 칸이 모자라는 좁은 폭에서는 기억한 배치를 두고 그 폭에 맞춰 다시 채운다.
import type { MonitorItem } from '@agentbridge/ui/protocol';

export interface Tile {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface Size {
  w: number;
  h: number;
}

/** 칸 한 변(px)과 칸 사이(px). */
export const CELL = 64;
export const GAP = 10;
/** 세로 칸 상한. */
export const MAX_H = 8;

type Kind = MonitorItem['kind'];

const DEFAULT: Record<Kind, Size> = {
  progress: { w: 3, h: 2 },
  text: { w: 3, h: 2 },
  donut: { w: 3, h: 3 },
  line: { w: 4, h: 3 },
  bar: { w: 4, h: 3 },
};

const MIN: Record<Kind, Size> = {
  progress: { w: 2, h: 2 },
  text: { w: 2, h: 1 },
  donut: { w: 2, h: 2 },
  line: { w: 3, h: 2 },
  bar: { w: 3, h: 2 },
};

/** 종류의 기본 크기. 긴 글(200자 넘음)은 한 단계 크다. */
export function defaultSize(item: MonitorItem): Size {
  if (item.kind === 'text' && item.text.length > 200) return { w: 4, h: 3 };
  // 모르는 종류(새 core가 더한 값)는 글 카드 크기(spec/03 2.2절).
  return DEFAULT[item.kind] ?? DEFAULT.text;
}

export function minSize(kind: Kind): Size {
  return MIN[kind] ?? MIN.text;
}

/** 판 폭(px)에 들어가는 열 수. 적어도 하나. */
export function columnsFor(width: number): number {
  return Math.max(1, Math.floor((width + GAP) / (CELL + GAP)));
}

/** 칸 수 → px(카드 크기), 칸 위치 → px(카드 자리). */
export const span = (n: number) => n * (CELL + GAP) - GAP;
export const offset = (n: number) => n * (CELL + GAP);

/** 크기를 그 종류의 최소와 판 열 수 · 세로 상한 사이로 맞춘다. */
export function clampSize(kind: Kind, size: Size, cols: number): Size {
  const min = minSize(kind);
  return {
    w: Math.max(Math.min(min.w, cols), Math.min(size.w, cols)),
    h: Math.max(min.h, Math.min(size.h, MAX_H)),
  };
}

class Board {
  private rows: boolean[][] = [];
  constructor(private cols: number) {}

  free(t: Tile): boolean {
    if (t.x < 0 || t.y < 0 || t.x + t.w > this.cols) return false;
    for (let y = t.y; y < t.y + t.h; y++) for (let x = t.x; x < t.x + t.w; x++) if (this.rows[y]?.[x]) return false;
    return true;
  }

  take(t: Tile): void {
    for (let y = t.y; y < t.y + t.h; y++) {
      const row = (this.rows[y] ??= []);
      for (let x = t.x; x < t.x + t.w; x++) row[x] = true;
    }
  }

  /** 위에서부터, 왼쪽부터 처음 들어가는 자리. */
  firstFit(w: number, h: number): Tile {
    for (let y = 0; ; y++) for (let x = 0; x + w <= this.cols; x++) if (this.free({ x, y, w, h })) return { x, y, w, h };
  }
}

/**
 * 카드 전부의 자리. `items` 순서가 기억한 자리가 없는 카드를 놓는 순서다. `pin`이 있으면 그 카드를 먼저 그 자리에 두고(끌어
 * 놓는 중이거나 크기를 바꾸는 중), 겹치는 카드는 빈 칸으로 비켜난다. 기억한 자리는 위 · 왼쪽부터 다시 놓는다. 그 자리가
 * 비었고 판에 들어가면 그대로, 아니면 처음 들어가는 자리로 간다.
 */
export function arrange(
  items: MonitorItem[],
  saved: Readonly<Record<string, Tile>>,
  cols: number,
  pin?: { key: string; tile: Tile },
): Record<string, Tile> {
  const board = new Board(cols);
  const out: Record<string, Tile> = {};
  const kindOf = new Map(items.map((i) => [i.key, i.kind]));
  const sized = (key: string, t: Tile): Tile => {
    const s = clampSize(kindOf.get(key)!, t, cols);
    return { x: Math.max(0, Math.min(t.x, cols - s.w)), y: Math.max(0, t.y), ...s };
  };
  const place = (key: string, want: Tile | null, size: Size) => {
    const t = want && board.free(want) ? want : board.firstFit(size.w, size.h);
    board.take(t);
    out[key] = t;
  };
  if (pin && kindOf.has(pin.key)) {
    const t = sized(pin.key, pin.tile);
    board.take(t);
    out[pin.key] = t;
  }
  const rest = items.filter((i) => out[i.key] === undefined);
  const remembered = rest
    .filter((i) => saved[i.key])
    .sort((a, b) => saved[a.key].y - saved[b.key].y || saved[a.key].x - saved[b.key].x);
  for (const i of remembered) {
    const t = sized(i.key, saved[i.key]);
    place(i.key, t, t);
  }
  for (const i of rest.filter((i) => !saved[i.key])) place(i.key, null, clampSize(i.kind, defaultSize(i), cols));
  return out;
}

/** 판 높이(칸 수). */
export function rowsOf(tiles: Record<string, Tile>): number {
  return Object.values(tiles).reduce((m, t) => Math.max(m, t.y + t.h), 0);
}

const STORE_KEY = 'agentbridge.monitorLayout';

type Saved = Record<string, Record<string, Tile>>;

function readAll(): Saved {
  try {
    const v = JSON.parse(localStorage.getItem(STORE_KEY) ?? '{}') as unknown;
    return v && typeof v === 'object' ? (v as Saved) : {};
  } catch {
    return {};
  }
}

const isTile = (t: unknown): t is Tile =>
  !!t && typeof t === 'object' && ['x', 'y', 'w', 'h'].every((k) => Number.isInteger((t as Record<string, unknown>)[k]));

/** 워크스페이스의 기억한 배치. 모양이 틀린 칸은 버린다. */
export function loadLayout(path: string): Record<string, Tile> {
  const raw = readAll()[path];
  if (!raw || typeof raw !== 'object') return {};
  return Object.fromEntries(Object.entries(raw).filter(([, t]) => isTile(t)));
}

export function saveLayout(path: string, tiles: Record<string, Tile>): void {
  const all = readAll();
  all[path] = tiles;
  try {
    localStorage.setItem(STORE_KEY, JSON.stringify(all));
  } catch {
    // 저장소가 가득 차면 이번 배치는 기억하지 못한다.
  }
}
