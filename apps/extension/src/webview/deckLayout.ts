// 열린 창 덱의 배치 계산 (0.10.0). DOM을 모른다 — 웹뷰(deck.ts)가 그리고 mocha가 시험한다.
//
// 카드는 고정 크기이고 뱀 순서로 깐다(짝수 줄 왼→오, 홀수 줄 오→왼). 그래서 한 워크스페이스의
// 칸들은 줄을 넘어가도 늘 맞닿아 있고, 박스는 한 덩어리로 꺾인다(ㄱ·ㄴ·ㄹ자).

export interface DeckGeometry {
  cardW: number;
  cardH: number;
  colGap: number;
  rowGap: number;
  padX: number;
  padTop: number;
  padBottom: number;
  /** 박스 테두리 굵기. */
  stroke: number;
}

export type Rect = [x: number, y: number, w: number, h: number];

export interface DeckCell {
  /** 몇 번째 워크스페이스의 칸인지. */
  group: number;
  /** 그 워크스페이스 안에서 몇 번째 카드인지. */
  index: number;
  r: number;
  c: number;
  x: number;
  y: number;
}

export interface DeckBox {
  /** 테두리 색으로 칠하는 사각형들. */
  outer: Rect[];
  /** 그 위를 박스 안쪽 색으로 덮어 테두리만 남기는 사각형들. */
  inner: Rect[];
  /**
   * 워크스페이스 이름표 자리 — 첫 칸 위 테두리 위의 왼쪽 점. maxW는 이름표가 넘지 않을 폭으로,
   * 박스 첫 줄의 오른쪽 끝에서 안쪽 여백만큼 뺀 데까지다.
   */
  label: { x: number; y: number; maxW: number };
}

export interface DeckLayout {
  cols: number;
  width: number;
  height: number;
  cells: DeckCell[];
  boxes: DeckBox[];
}

export const DECK_GEOMETRY: DeckGeometry = {
  cardW: 76,
  cardH: 104,
  colGap: 8,
  rowGap: 20,
  padX: 10,
  padTop: 16,
  padBottom: 12,
  stroke: 1,
};

/** 하니스 캐릭터 그림의 원본 크기(px). deckSprites가 이 크기로 그리고, 카드가 spriteScale배로 띄운다. */
export const SPRITE_W = 26;
export const SPRITE_H = 30;

/**
 * 카드 안쪽 치수(px). 웹뷰가 이 값으로 카드를 꾸미고, 시험이 내용이 카드 높이 안에 드는지 잰다.
 * 위에서부터 테두리·위 여백·스프라이트·간격·이름 줄·간격·시간 줄·아래 여백·테두리 순이다.
 */
export const CARD_CONTENT = {
  border: 1,
  padTop: 5,
  padBottom: 4,
  padX: 4,
  spriteScale: 2,
  gap: 2,
  nameLine: 14,
  timeLine: 12,
} as const;

/** 카드 안 내용이 차지하는 높이. */
export function cardContentHeight(c: typeof CARD_CONTENT = CARD_CONTENT): number {
  return 2 * c.border + c.padTop + c.padBottom + SPRITE_H * c.spriteScale + 2 * c.gap + c.nameLine + c.timeLine;
}

/** 이름표 좌우 안쪽 여백. 이름표 왼쪽 끝이 박스 왼쪽 모서리에서 이만큼 들어가고, 오른쪽도 그만큼 남긴다. */
export const LABEL_INSET = 5;

/** 폭에 들어가는 열 수. 카드 한 장보다 좁아도 1열이다. */
export function columns(width: number, cardW: number, gap: number): number {
  return Math.max(1, Math.floor((width + gap) / (cardW + gap)));
}

/** k번째 칸의 줄·열. 홀수 줄은 오른쪽에서 왼쪽으로 채운다. */
export function snakeCell(k: number, cols: number): { r: number; c: number } {
  const r = Math.floor(k / cols);
  const c = k % cols;
  return { r, c: r % 2 === 1 ? cols - 1 - c : c };
}

// 칸을 넓힌 사각형 + 맞닿은 칸 사이 다리 + 2×2 가운데 메우기. 바깥 사각형을 테두리 색으로,
// 한 겹 안쪽을 박스 안쪽 색으로 덮는다. 안쪽 다리는 1px씩 더 넓혀 이음매에 선이 남지 않게 한다.
export function boxes(cells: DeckCell[], g: DeckGeometry): { outer: Rect[]; inner: Rect[] } {
  const ex = g.colGap / 2 - 1.5;
  const ey = g.rowGap / 2 - 2.5;
  const s = g.stroke;
  const tw = g.cardW;
  const th = g.cardH;
  const outer: Rect[] = [];
  const inner: Rect[] = [];
  const key = (r: number, c: number): string => `${r}:${c}`;
  const map = new Map(cells.map((c) => [key(c.r, c.c), c]));

  for (const c of cells) {
    outer.push([c.x - ex, c.y - ey, tw + 2 * ex, th + 2 * ey]);
    inner.push([c.x - ex + s, c.y - ey + s, tw + 2 * ex - 2 * s, th + 2 * ey - 2 * s]);

    const right = map.get(key(c.r, c.c + 1));
    if (right) {
      const x0 = c.x + tw + ex;
      const w = right.x - ex - x0;
      outer.push([x0, c.y - ey, w, th + 2 * ey]);
      inner.push([x0 - s - 1, c.y - ey + s, w + 2 * s + 2, th + 2 * ey - 2 * s]);
    }
    const down = map.get(key(c.r + 1, c.c));
    const diag = map.get(key(c.r + 1, c.c + 1));
    if (right && down && diag) {
      const x0 = c.x + tw + ex;
      const y0 = c.y + th + ey;
      const w = right.x - ex - x0;
      const h = diag.y - ey - y0;
      outer.push([x0, y0, w, h]);
      inner.push([x0 - s - 1, y0 - s - 1, w + 2 * s + 2, h + 2 * s + 2]);
    }
    if (down) {
      const y0 = c.y + th + ey;
      const h = down.y - ey - y0;
      outer.push([c.x - ex, y0, tw + 2 * ex, h]);
      inner.push([c.x - ex + s, y0 - s - 1, tw + 2 * ex - 2 * s, h + 2 * s + 2]);
    }
  }
  return { outer, inner };
}

/**
 * 워크스페이스별 카드 수를 받아 한 판의 칸·박스·이름표 자리를 낸다.
 * @param counts 덱 순서대로 워크스페이스마다 카드 수
 * @param width 덱의 바깥 폭(px)
 */
export function layoutDeck(counts: number[], width: number, g: DeckGeometry = DECK_GEOMETRY): DeckLayout {
  const cols = columns(width - 2 * g.padX, g.cardW, g.colGap);
  const cells: DeckCell[] = [];
  let k = 0;
  counts.forEach((n, group) => {
    for (let index = 0; index < n; index++, k++) {
      const { r, c } = snakeCell(k, cols);
      cells.push({ group, index, r, c, x: g.padX + c * (g.cardW + g.colGap), y: g.padTop + r * (g.cardH + g.rowGap) });
    }
  });

  const ex = g.colGap / 2 - 1.5;
  const ey = g.rowGap / 2 - 2.5;
  const out: DeckBox[] = counts.map((_, group) => {
    const own = cells.filter((c) => c.group === group);
    const first = own[0];
    if (!first) return { ...boxes(own, g), label: { x: 0, y: 0, maxW: 0 } };
    // 첫 줄에서 박스의 오른쪽 끝. 뱀 순서라 홀수 줄에서 시작하면 첫 칸이 그 줄의 오른쪽 끝이다.
    const rowRight = Math.max(...own.filter((c) => c.r === first.r).map((c) => c.x)) + g.cardW + ex;
    const x = first.x - ex + LABEL_INSET;
    return {
      ...boxes(own, g),
      label: { x, y: first.y - ey, maxW: Math.max(0, rowRight - LABEL_INSET - x) },
    };
  });

  const rows = k === 0 ? 0 : Math.floor((k - 1) / cols) + 1;
  return {
    cols,
    width: 2 * g.padX + cols * g.cardW + (cols - 1) * g.colGap,
    height: rows === 0 ? 0 : g.padTop + rows * (g.cardH + g.rowGap) - g.rowGap + g.padBottom,
    cells,
    boxes: out,
  };
}
