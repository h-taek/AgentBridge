// 열린 창 보드의 배치 계산 (0.10.0). DOM을 모른다 — 웹뷰(board.ts)가 그리고 mocha가 시험한다.
//
// 카드는 고정 크기이고 칸은 뱀 순서로 차지한다(짝수 줄 왼→오, 홀수 줄 오→왼). 그래서 한 워크스페이스의
// 칸들은 줄을 넘어가도 늘 맞닿아 있고, 박스는 한 덩어리로 꺾인다(ㄱ·ㄴ·ㄹ자). 묶음 안의 카드는 그 칸들을
// 왼쪽 위부터 읽는 순서로 채운다.

export interface BoardGeometry {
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

export interface BoardCell {
  /** 몇 번째 워크스페이스의 칸인지. */
  group: number;
  /** 그 워크스페이스 안에서 몇 번째 카드인지. */
  index: number;
  r: number;
  c: number;
  x: number;
  y: number;
}

export interface BoardBox {
  /** 테두리 색으로 칠하는 사각형들. */
  outer: Rect[];
  /** 그 위를 박스 안쪽 색으로 덮어 테두리만 남기는 사각형들. */
  inner: Rect[];
  /** 바깥 모서리를 계단으로 깎을 때 지우는(바탕색) 사각형들. */
  notch: Rect[];
  /** 깎은 모서리의 계단 테두리(테두리 색) 사각형들. */
  step: Rect[];
  /**
   * 워크스페이스 이름표 자리 — 첫 카드 위 박스 선의 바깥 위 끝, 깎인 모서리를 지난 점. 이름표는 여기서
   * 아래로 내려와 첫 카드 윗부분에 겹친다. maxW는 박스 첫 줄 오른쪽의 깎인 모서리 앞까지의 폭이다.
   */
  label: { x: number; y: number; maxW: number };
}

export interface BoardLayout {
  cols: number;
  width: number;
  height: number;
  cells: BoardCell[];
  boxes: BoardBox[];
}

/** 카드 크기 프리셋. 기본은 medium이다. */
export type CardSize = 'small' | 'medium' | 'large';

/** 프리셋마다 카드 높이가 노리는 화면 높이 비율. 1512×982 화면의 medium이 160이다. */
export const CARD_SIZE_RATIO: Record<CardSize, number> = { small: 0.13, medium: 0.165, large: 0.2 };

/** 캐릭터 배율 기본값(1512×982 화면의 medium). 시험과 첫 그리기가 쓴다. */
export const DEFAULT_SPRITE_SCALE = 4;

/** 카드 높이에서 캐릭터를 뺀 부분 — 테두리·여백·이름 줄과 아래 여유 3px. */
const CARD_FRAME = 40;

/** 캐릭터 배율 k의 카드 한 변(px). 배율이 정수라 카드는 SPRITE_H 단위로 커진다. */
export function cardSide(k: number): number {
  return CARD_FRAME + SPRITE_H * k;
}

/** 화면 높이(CSS px)와 프리셋으로 캐릭터 배율을 고른다 — 카드 높이가 목표 비율에 가장 가깝게. 최소 2배다. */
export function spriteScaleFor(screenHeight: number, size: CardSize): number {
  const target = screenHeight * CARD_SIZE_RATIO[size];
  return Math.max(2, Math.round((target - CARD_FRAME) / SPRITE_H));
}

/**
 * 캐릭터 배율 k의 보드 치수. 카드 사이 간격은 카드 한 변의 1/10을 따라간다 — 박스 선이 간격 한가운데를
 * 지나므로 반으로 나눠도 정수가 되게 짝수로 맞춘다. 바깥 여백은 같다.
 */
export function boardGeometry(k: number): BoardGeometry {
  const side = cardSide(k);
  const gap = 2 * Math.round(side / 20);
  return { ...BOARD_GEOMETRY, cardW: side, cardH: side, colGap: gap, rowGap: gap };
}

export const BOARD_GEOMETRY: BoardGeometry = {
  cardW: 160,
  cardH: 160,
  // 카드 사이 간격은 가로세로 같다. 묶음 박스 테두리는 간격 한가운데를 지난다.
  colGap: 16,
  rowGap: 16,
  padX: 10,
  padTop: 16,
  padBottom: 12,
  stroke: 3,
};

/** 하니스 캐릭터 그림의 원본 크기(px). boardSprites가 이 크기로 그리고, 카드가 spriteScale배로 띄운다. */
export const SPRITE_W = 26;
export const SPRITE_H = 30;

/**
 * 카드 안쪽 치수(px). 웹뷰가 이 값으로 카드를 꾸미고, 시험이 내용이 카드 높이 안에 드는지 잰다.
 * 세로로는 테두리·여백·캐릭터·이름 줄·여백·테두리 순이다. 경과 시간은 왼쪽 위 구석에 겹쳐 놓아
 * 높이를 쓰지 않는다. 캐릭터는 픽셀이 뭉개지지 않게 정수 배율이다.
 */
export const CARD_CONTENT = {
  border: 3,
  pad: 7,
  nameSize: 13,
  nameLine: 17,
  timeSize: 11,
} as const;

/** 캐릭터 배율 k일 때 카드 안 내용이 차지하는 높이. */
export function cardContentHeight(k: number, c: typeof CARD_CONTENT = CARD_CONTENT): number {
  return 2 * c.border + 2 * c.pad + SPRITE_H * k + c.nameLine;
}

/**
 * 픽셀 모서리의 계단 한 칸(px). 테두리 굵기와 같다 — 테두리가 한 픽셀이다. 바깥 모서리는 3칸에 걸쳐
 * 두 번 꺾인다 — 꼭짓점에서 가로 3칸·세로 1칸, 가로 1칸·세로 3칸을 깎는다. 카드도 같은 모양이다.
 */
export const PIXEL = 3;

/** 이웃한 두 묶음 박스 테두리 사이의 틈(px). 박스 선은 카드 사이 간격 한가운데에서 이만큼 벌어진다. */
export const BOX_SPACE = 2;

/** 이름표 좌우 자리. 박스 위 선이 깎인 모서리를 지나 시작하는 곳이다. 오른쪽도 그만큼 남긴다. */
export const LABEL_INSET = 3 * PIXEL;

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
// 꼭짓점 (x0, y0)의 바깥 모서리를 계단으로 깎는다. sx·sy는 박스 안쪽 방향(+1/-1)이다. 왼쪽 위
// 모서리 기준으로 그린 조각을 방향에 맞게 뒤집는다. 계단 테두리 굵기는 t.
function pixelCorner(x0: number, y0: number, sx: 1 | -1, sy: 1 | -1, t: number, notch: Rect[], step: Rect[]): void {
  const P = PIXEL;
  const place = (lx: number, ly: number, w: number, h: number): Rect => [
    sx > 0 ? x0 + lx : x0 - lx - w,
    sy > 0 ? y0 + ly : y0 - ly - h,
    w,
    h,
  ];
  notch.push(place(0, 0, 3 * P, P), place(0, P, P, 2 * P));
  step.push(
    place(3 * P, 0, t, P + t),
    place(P, P, 2 * P + t, t),
    place(P, P, t, 2 * P + t),
    place(0, 3 * P, P + t, t),
  );
}

// 오목한 꼭짓점 (x0, y0)을 계단으로 둥글린다. qx·qy는 박스 바깥 쪽 사분면 방향이다. 테두리가 한
// 픽셀(PIXEL) 굵기라는 전제로 픽셀 단위로 그린다 — 바깥 사분면 좌표 (i, j), 기존 테두리는 i = -1 열과
// j = -1 줄이다. 꼭짓점 가까운 테두리 세 칸씩(-1..1)을 지우고 (0,0)·(1,0)·(0,1)을 칠해 바깥으로
// 부푼 계단을 만든다. 지운 자리는 박스 안쪽이 되는데 안쪽이 바탕색이라 지우는 것으로 끝난다.
function pixelInnerCorner(x0: number, y0: number, qx: 1 | -1, qy: 1 | -1, notch: Rect[], step: Rect[]): void {
  const u = PIXEL;
  const place = (i: number, j: number, w: number, h: number): Rect => [
    qx > 0 ? x0 + i * u : x0 - (i + w) * u,
    qy > 0 ? y0 + j * u : y0 - (j + h) * u,
    w * u,
    h * u,
  ];
  notch.push(place(-1, -1, 3, 1), place(-1, 0, 1, 2));
  step.push(place(0, 0, 2, 1), place(0, 1, 1, 1));
}

export function boxes(cells: BoardCell[], g: BoardGeometry): { outer: Rect[]; inner: Rect[]; notch: Rect[]; step: Rect[] } {
  const ex = g.colGap / 2 - BOX_SPACE / 2;
  const ey = g.rowGap / 2 - BOX_SPACE / 2;
  const s = g.stroke;
  const tw = g.cardW;
  const th = g.cardH;
  const outer: Rect[] = [];
  const inner: Rect[] = [];
  const notch: Rect[] = [];
  const step: Rect[] = [];
  const key = (r: number, c: number): string => `${r}:${c}`;
  const map = new Map(cells.map((c) => [key(c.r, c.c), c]));

  // 바깥으로 튀어나온 모서리만 깎는다 — 그 방향 양쪽에 이웃 칸이 없는 꼭짓점이다.
  for (const c of cells) {
    const left = map.has(key(c.r, c.c - 1));
    const right = map.has(key(c.r, c.c + 1));
    const up = map.has(key(c.r - 1, c.c));
    const down = map.has(key(c.r + 1, c.c));
    const x0 = c.x - ex;
    const x1 = c.x + tw + ex;
    const y0 = c.y - ey;
    const y1 = c.y + th + ey;
    if (!left && !up) pixelCorner(x0, y0, 1, 1, s, notch, step);
    if (!right && !up) pixelCorner(x1, y0, -1, 1, s, notch, step);
    if (!left && !down) pixelCorner(x0, y1, 1, -1, s, notch, step);
    if (!right && !down) pixelCorner(x1, y1, -1, -1, s, notch, step);

    // 오목한 꼭짓점: 한 격자점을 둘러싼 네 칸 중 셋만 있을 때다. 비어 있는 칸의 가로 이웃(이 칸)에서
    // 한 번만 센다 — 옆(h)이 비고, 위아래(v) 칸과 그 대각 칸이 있으면 그 사이 꼭짓점이 오목하다.
    for (const h of [-1, 1] as const) {
      for (const v of [-1, 1] as const) {
        const side = map.has(key(c.r, c.c + h));
        const vert = map.get(key(c.r + v, c.c));
        const diag = map.has(key(c.r + v, c.c + h));
        if (side || !vert || !diag) continue;
        const cx = h > 0 ? x1 : x0;
        const cy = v < 0 ? vert.y + th + ey : vert.y - ey;
        pixelInnerCorner(cx, cy, h, v > 0 ? -1 : 1, notch, step);
      }
    }
  }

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
  return { outer, inner, notch, step };
}

/**
 * 열 수가 정해진 뒤 남는 폭을 양 끝에 반씩 나눠 카드 묶음을 가운데에 둔다. 카드 사이 간격은
 * 그대로다. 폭이 모자라면 기본 여백 그대로. 픽셀 경계가 흐려지지 않게 정수로 내린다.
 */
function center(g: BoardGeometry, cols: number, width: number): BoardGeometry {
  const grid = cols * g.cardW + (cols - 1) * g.colGap;
  const padX = Math.floor((width - grid) / 2);
  return padX > g.padX ? { ...g, padX } : g;
}

/**
 * 워크스페이스별 카드 수를 받아 한 판의 칸·박스·이름표 자리를 낸다.
 * @param counts 보드 순서대로 워크스페이스마다 카드 수
 * @param width 보드의 바깥 폭(px)
 */
export function layoutBoard(counts: number[], width: number, base: BoardGeometry = BOARD_GEOMETRY): BoardLayout {
  const cols = columns(width - 2 * base.padX, base.cardW, base.colGap);
  const g = center(base, cols, width);
  const cells: BoardCell[] = [];
  let k = 0;
  counts.forEach((n, group) => {
    for (let index = 0; index < n; index++, k++) {
      const { r, c } = snakeCell(k, cols);
      cells.push({ group, index, r, c, x: g.padX + c * (g.cardW + g.colGap), y: g.padTop + r * (g.cardH + g.rowGap) });
    }
  });
  // 묶음이 차지하는 칸은 뱀 순서로 정하고, 묶음 안의 카드는 그 칸들을 왼쪽 위부터 읽는 순서로 채운다.
  counts.forEach((_, group) => {
    cells
      .filter((c) => c.group === group)
      .sort((a, b) => a.r - b.r || a.c - b.c)
      .forEach((c, i) => (c.index = i));
  });

  const ex = g.colGap / 2 - BOX_SPACE / 2;
  const ey = g.rowGap / 2 - BOX_SPACE / 2;
  const out: BoardBox[] = counts.map((_, group) => {
    const own = cells.filter((c) => c.group === group);
    // 첫 카드 칸 — 박스 첫 줄의 왼쪽 끝이다.
    const first = own.find((c) => c.index === 0);
    if (!first) return { ...boxes(own, g), label: { x: 0, y: 0, maxW: 0 } };
    // 첫 줄에서 박스의 오른쪽 끝.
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
