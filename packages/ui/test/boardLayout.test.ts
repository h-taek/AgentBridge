import { describe, it } from 'node:test';
import { strict as assert } from 'node:assert';
import {
  columns,
  snakeCell,
  layoutBoard,
  cardContentHeight,
  cardSide,
  boardGeometry,
  spriteScaleFor,
  CARD_CONTENT,
  BOARD_GEOMETRY,
  DEFAULT_SPRITE_SCALE,
  LABEL_INSET,
  BOX_SPACE,
  PIXEL,
  SPRITE_W,
  type BoardLayout,
  type Rect,
} from '../src/board/boardLayout.ts';

const g = BOARD_GEOMETRY;
// 바깥 폭 = 양쪽 여백 + n열.
const widthFor = (n: number): number => 2 * g.padX + n * g.cardW + (n - 1) * g.colGap;

// 사각형끼리 겹치거나 맞닿으면 이어진 것으로 보고 덩어리 수를 센다.
function touches(a: Rect, b: Rect): boolean {
  return a[0] <= b[0] + b[2] && b[0] <= a[0] + a[2] && a[1] <= b[1] + b[3] && b[1] <= a[1] + a[3];
}
function components(rects: Rect[]): number {
  const seen = new Set<number>();
  let n = 0;
  for (let i = 0; i < rects.length; i++) {
    if (seen.has(i)) continue;
    n++;
    const stack = [i];
    seen.add(i);
    while (stack.length) {
      const cur = stack.pop()!;
      for (let j = 0; j < rects.length; j++) {
        if (!seen.has(j) && touches(rects[cur], rects[j])) {
          seen.add(j);
          stack.push(j);
        }
      }
    }
  }
  return n;
}
const contains = (outer: Rect, x: number, y: number): boolean =>
  x >= outer[0] && x <= outer[0] + outer[2] && y >= outer[1] && y <= outer[1] + outer[3];
const ex = g.colGap / 2 - BOX_SPACE / 2;
const ey = g.rowGap / 2 - BOX_SPACE / 2;

// 사각형 안을 1px 간격(끝점 포함)으로 훑은 점들.
function samples(r: Rect): Array<[number, number]> {
  const xs: number[] = [];
  const ys: number[] = [];
  for (let x = r[0]; x < r[0] + r[2]; x++) xs.push(x);
  for (let y = r[1]; y < r[1] + r[3]; y++) ys.push(y);
  xs.push(r[0] + r[2]);
  ys.push(r[1] + r[3]);
  return xs.flatMap((x) => ys.map((y): [number, number] => [x, y]));
}

// 박스마다 안쪽 사각형이 그 박스의 바깥 사각형들 안에 드는지. board.ts는 바깥을 다 그린 뒤 안쪽을
// 덮으므로, 안쪽이 바깥을 벗어나면 이웃 박스의 테두리를 지운다.
function assertInnerInsideOuter(l: BoardLayout): void {
  l.boxes.forEach((box, i) => {
    for (const inner of box.inner) {
      for (const [x, y] of samples(inner)) {
        assert.ok(box.outer.some((o) => contains(o, x, y)), `box ${i} inner ${inner} point ${x},${y}`);
      }
    }
  });
}

describe('boardLayout', () => {
  describe('columns', () => {
    it('폭에 들어가는 만큼 열을 둔다', () => {
      assert.equal(columns(76, 76, 8), 1);
      assert.equal(columns(160, 76, 8), 2);
      assert.equal(columns(159, 76, 8), 1);
      assert.equal(columns(244, 76, 8), 3);
      assert.equal(columns(300, 76, 8), 3);
    });
    it('카드 한 장보다 좁아도 1열이다', () => {
      assert.equal(columns(40, 76, 8), 1);
      assert.equal(columns(0, 76, 8), 1);
    });
    it('layoutBoard은 바깥 여백을 빼고 열을 센다', () => {
      assert.equal(layoutBoard([1], widthFor(3)).cols, 3);
      assert.equal(layoutBoard([1], widthFor(3) - 1).cols, 2);
      assert.equal(layoutBoard([1], 10).cols, 1);
    });
  });

  describe('묶음 안 카드 순서', () => {
    it('묶음이 차지하는 칸은 뱀 순서, 묶음 안 카드는 왼쪽 위부터 읽는 순서다', () => {
      // 3열, [2, 4]: 둘째 묶음은 첫 줄 오른쪽 끝 한 칸과 둘째 줄 세 칸을 차지한다.
      const l = layoutBoard([2, 4], widthFor(3));
      const order = (group: number): number[][] =>
        l.cells.filter((c) => c.group === group).sort((a, b) => a.index - b.index).map((c) => [c.r, c.c]);
      assert.deepEqual(order(0), [[0, 0], [0, 1]]);
      assert.deepEqual(order(1), [[0, 2], [1, 0], [1, 1], [1, 2]]);
    });
  });

  describe('뱀 순서', () => {
    it('짝수 줄은 왼→오, 홀수 줄은 오→왼으로 채운다', () => {
      const got = Array.from({ length: 9 }, (_, k) => snakeCell(k, 3));
      assert.deepEqual(got, [
        { r: 0, c: 0 }, { r: 0, c: 1 }, { r: 0, c: 2 },
        { r: 1, c: 2 }, { r: 1, c: 1 }, { r: 1, c: 0 },
        { r: 2, c: 0 }, { r: 2, c: 1 }, { r: 2, c: 2 },
      ]);
    });
    it('칸 좌표는 열·줄에서 나온다', () => {
      const l = layoutBoard([4], widthFor(3));
      const fourth = l.cells[3];
      assert.equal(fourth.x, g.padX + 2 * (g.cardW + g.colGap));
      assert.equal(fourth.y, g.padTop + (g.cardH + g.rowGap));
    });
  });

  describe('워크스페이스 박스', () => {
    // 3열에 다섯 장 + 세 장: 앞은 ㄱ자(0줄 셋, 1줄 오른쪽 둘), 뒤는 ㄴ자(1줄 왼쪽 하나, 2줄 앞 둘).
    const l = layoutBoard([5, 3], widthFor(3));
    const [a, b] = l.boxes;

    it('줄을 넘어가는 워크스페이스도 바깥선이 한 덩어리다', () => {
      assert.deepEqual(
        l.cells.filter((c) => c.group === 0).map((c) => [c.r, c.c]),
        [[0, 0], [0, 1], [0, 2], [1, 2], [1, 1]],
      );
      assert.deepEqual(
        l.cells.filter((c) => c.group === 1).map((c) => [c.r, c.c]),
        [[1, 0], [2, 0], [2, 1]],
      );
      assert.equal(components(a.outer), 1);
      assert.equal(components(b.outer), 1);
    });

    it('2×2로 모인 칸의 가운데를 메운다', () => {
      // ㄱ자의 (0,1)(0,2)(1,1)(1,2)가 모인 네 귀퉁이 사이 점
      const x = g.padX + 2 * g.cardW + 1.5 * g.colGap;
      const y = g.padTop + g.cardH + g.rowGap / 2;
      assert.ok(a.outer.some((r) => contains(r, x, y)), '바깥 메우기');
      assert.ok(a.inner.some((r) => contains(r, x, y)), '안쪽 메우기');
      // ㄴ자는 2×2가 없어 같은 자리의 점이 비어 있다
      const bx = g.padX + g.cardW + 0.5 * g.colGap;
      const by = g.padTop + 2 * g.cardH + 1.5 * g.rowGap;
      assert.ok(!b.outer.some((r) => contains(r, bx, by)));
    });

    it('맞닿은 두 워크스페이스는 바깥선을 나누지 않는다', () => {
      for (const ra of a.outer) for (const rb of b.outer) assert.ok(!touches(ra, rb), `${ra} / ${rb}`);
    });

    it('이름표는 각 워크스페이스 첫 카드 위 박스 선의 위끝에서 시작한다', () => {
      const firstA = l.cells.find((c) => c.group === 0 && c.index === 0)!;
      const firstB = l.cells.find((c) => c.group === 1 && c.index === 0)!;
      assert.deepEqual([a.label.x, a.label.y], [firstA.x - ex + LABEL_INSET, firstA.y - ey]);
      assert.deepEqual([b.label.x, b.label.y], [firstB.x - ex + LABEL_INSET, firstB.y - ey]);
      // 위 테두리 = 첫 칸 바깥 사각형의 윗변
      assert.equal(a.outer[0][1], a.label.y);
    });

  });

  describe('이름표 최대 폭 — 박스 첫 줄 폭에서 안쪽 여백을 뺀 만큼', () => {
    it('첫 줄을 다 차지하면 그 줄 끝까지다', () => {
      const [a] = layoutBoard([5, 3], widthFor(3)).boxes;
      const rowRight = g.padX + 3 * g.cardW + 2 * g.colGap + ex;
      assert.equal(a.label.maxW, rowRight - LABEL_INSET - a.label.x);
      // 이름표 왼쪽 끝이 모서리에서 들어간 만큼 오른쪽도 남는다 = 박스 첫 줄 폭 - 양쪽 여백
      assert.equal(a.label.maxW, 3 * g.cardW + 2 * g.colGap + 2 * ex - 2 * LABEL_INSET);
    });
    it('첫 줄에 한 칸뿐이면 그 칸 폭까지다', () => {
      const [, b] = layoutBoard([5, 3], widthFor(3)).boxes;
      assert.equal(b.label.maxW, g.cardW + 2 * ex - 2 * LABEL_INSET);
    });
    it('홀수 줄에서 시작해도 이름표는 첫 줄 왼쪽 끝 칸(첫 카드)에서 시작해 그 줄 끝까지다', () => {
      const l = layoutBoard([3, 2], widthFor(3));
      const b = l.boxes[1];
      const first = l.cells.find((c) => c.group === 1 && c.index === 0)!;
      assert.deepEqual([first.r, first.c], [1, 1]);
      assert.equal(b.label.x, first.x - ex + LABEL_INSET);
      assert.equal(b.label.maxW, 2 * g.cardW + g.colGap + 2 * ex - 2 * LABEL_INSET);
    });
    it('카드가 없는 워크스페이스는 0이다', () => {
      assert.equal(layoutBoard([0], widthFor(3)).boxes[0].label.maxW, 0);
    });
  });

  describe('경계 배치', () => {
    it('카드 한 장', () => {
      const l = layoutBoard([1], widthFor(3));
      assert.deepEqual(
        l.cells.map((c) => [c.r, c.c, c.x, c.y]),
        [[0, 0, g.padX, g.padTop]],
      );
      assert.equal(l.height, g.padTop + g.cardH + g.padBottom);
      assert.equal(l.boxes[0].outer.length, 1);
      assert.deepEqual(l.boxes[0].outer[0], [g.padX - ex, g.padTop - ey, g.cardW + 2 * ex, g.cardH + 2 * ey]);
      assert.equal(l.boxes[0].label.maxW, g.cardW + 2 * ex - 2 * LABEL_INSET);
    });

    it('카드 한 장보다 좁으면 1열로 세로로 내려가고 폭이 음수가 되지 않는다', () => {
      const l = layoutBoard([3], 10);
      assert.equal(l.cols, 1);
      assert.deepEqual(
        l.cells.map((c) => [c.r, c.c]),
        [[0, 0], [1, 0], [2, 0]],
      );
      assert.equal(l.width, 2 * g.padX + g.cardW);
      assert.equal(l.height, g.padTop + 3 * (g.cardH + g.rowGap) - g.rowGap + g.padBottom);
      assert.equal(components(l.boxes[0].outer), 1);
      assert.ok(l.boxes[0].label.maxW > 0);
      for (const r of [...l.boxes[0].outer, ...l.boxes[0].inner]) assert.ok(r[2] > 0 && r[3] > 0, `${r}`);
    });

    it('한 줄을 꼭 채운 워크스페이스 다음은 다음 줄 오른쪽 끝에서 시작한다', () => {
      const l = layoutBoard([3, 2], widthFor(3));
      assert.deepEqual(
        l.cells.filter((c) => c.group === 0).map((c) => [c.r, c.c]),
        [[0, 0], [0, 1], [0, 2]],
      );
      assert.deepEqual(
        l.cells.filter((c) => c.group === 1).map((c) => [c.r, c.c]),
        [[1, 2], [1, 1]],
      );
      assert.equal(components(l.boxes[0].outer), 1);
      assert.equal(components(l.boxes[1].outer), 1);
    });

    it('박스마다 안쪽 사각형은 그 박스의 바깥 안에 든다', () => {
      assertInnerInsideOuter(layoutBoard([5, 3], widthFor(3)));
      assertInnerInsideOuter(layoutBoard([3, 2], widthFor(3)));
      assertInnerInsideOuter(layoutBoard([7, 1, 4], widthFor(2)));
      assertInnerInsideOuter(layoutBoard([3], 10));
      assertInnerInsideOuter(layoutBoard([1], widthFor(3)));
    });
  });

  describe('픽셀 모서리', () => {
    it('바깥으로 튀어나온 꼭짓점만 깎는다 — 한 칸 박스는 넷, ㄱ자 박스는 다섯', () => {
      const one = layoutBoard([1], widthFor(3)).boxes[0];
      assert.equal(one.notch.length, 4 * 2);
      assert.equal(one.step.length, 4 * 4);
      // 3열에 4장: 첫 줄 셋, 둘째 줄은 오른쪽 끝 하나(뱀 순서) → ㄱ자, 튀어나온 꼭짓점 다섯
      const l = layoutBoard([4], widthFor(3)).boxes[0];
      // 볼록 다섯(지움 2개씩) + 오목 하나(지움 2개)
      assert.equal(l.notch.length, 5 * 2 + 2);
      assert.equal(l.step.length, 5 * 4 + 2);
    });
    it('오목한 꼭짓점은 바깥 사분면으로 부푼 계단이다 — 3열에 4장이면 첫 줄 가운데 칸 아래', () => {
      const lay = layoutBoard([4], widthFor(3));
      // 둘째 줄의 한 장(r1, c2) 왼쪽 위가 오목하다: 그 칸의 왼쪽 테두리와 첫 줄의 아래 테두리가 만난다
      const cell = lay.cells[3];
      assert.deepEqual([cell.r, cell.c], [1, 2]);
      const x0 = cell.x - ex;
      const y0 = lay.cells[1].y + g.cardH + ey;
      const steps = lay.boxes[0].step.slice(-2);
      assert.deepEqual(steps, [
        [x0 - 2 * PIXEL, y0, 2 * PIXEL, PIXEL],
        [x0 - PIXEL, y0 + PIXEL, PIXEL, PIXEL],
      ]);
    });
    it('왼쪽 위 꼭짓점은 가로 3칸·세로 1칸, 가로 1칸·세로 3칸을 지운다', () => {
      const lay = layoutBoard([1], widthFor(3));
      const c = lay.cells[0];
      const x0 = c.x - ex, y0 = c.y - ey;
      assert.deepEqual(lay.boxes[0].notch.slice(0, 2), [
        [x0, y0, 3 * PIXEL, PIXEL],
        [x0, y0 + PIXEL, PIXEL, 2 * PIXEL],
      ]);
    });
  });

  describe('가운데 두기', () => {
    it('카드 사이 간격은 그대로이고 남는 폭을 양 끝에 반씩 나눈다', () => {
      const W = widthFor(2) + 90;
      const l = layoutBoard([2], W);
      assert.equal(l.cols, 2);
      const [a, b] = l.cells;
      assert.equal(b.x - (a.x + g.cardW), g.colGap);
      const left = a.x;
      const right = W - (b.x + g.cardW);
      assert.ok(Math.abs(left - right) <= 1, `양 끝 ${left}/${right}`);
    });
    it('한 열이면 가운데에 둔다', () => {
      const l = layoutBoard([1], g.cardW + 100);
      assert.equal(l.cells[0].x, 50);
    });
    it('딱 맞는 폭이면 기본 여백 그대로다', () => {
      const l = layoutBoard([3], widthFor(3));
      assert.equal(l.cells[0].x, g.padX);
      assert.equal(l.cells[1].x - l.cells[0].x, g.cardW + g.colGap);
    });
  });

  describe('카드 안 내용', () => {
    it('어느 배율에서도 세로로 카드 안에 여유를 두고 든다', () => {
      for (let k = 2; k <= 10; k++) {
        const margin = cardSide(k) - cardContentHeight(k);
        assert.ok(margin >= 2, `배율 ${k} 여유 ${margin}px`);
      }
    });
    it('어느 배율에서도 가로로 스프라이트가 카드 안에 든다', () => {
      const c = CARD_CONTENT;
      for (let k = 2; k <= 10; k++) assert.ok(SPRITE_W * k + 2 * c.pad + 2 * c.border <= cardSide(k));
    });
    it('기본 배율의 카드는 160 정사각형이고 기본 치수와 같다', () => {
      assert.equal(g.cardW, 160);
      assert.equal(g.cardH, 160);
      assert.deepEqual(boardGeometry(DEFAULT_SPRITE_SCALE), BOARD_GEOMETRY);
    });
  });

  it('카드가 없으면 높이가 0이다', () => {
    const l = layoutBoard([], widthFor(3));
    assert.equal(l.height, 0);
    assert.deepEqual(l.cells, []);
  });

  describe('카드 크기 프리셋', () => {
    it('1512×982 화면에서 소·중·대는 130·160·190이다', () => {
      assert.deepEqual(
        (['small', 'medium', 'large'] as const).map((p) => cardSide(spriteScaleFor(982, p))),
        [130, 160, 190],
      );
    });
    it('화면이 높으면 같은 프리셋도 카드가 커지고, 아주 낮아도 배율은 2 밑으로 가지 않는다', () => {
      assert.ok(spriteScaleFor(1440, 'medium') > spriteScaleFor(982, 'medium'));
      assert.equal(spriteScaleFor(300, 'small'), 2);
    });
    it('간격은 카드 한 변의 1/10 근처 짝수이고 카드를 따라 커진다', () => {
      assert.equal(boardGeometry(4).colGap, 16);
      let prev = 0;
      for (let k = 2; k <= 10; k++) {
        const geo = boardGeometry(k);
        assert.equal(geo.colGap % 2, 0);
        assert.equal(geo.rowGap, geo.colGap);
        assert.ok(Math.abs(geo.colGap - geo.cardW / 10) <= 1);
        assert.ok(geo.colGap >= prev);
        prev = geo.colGap;
      }
    });
    it('어느 배율에서도 박스 안쪽이 테두리 안에 든다', () => {
      for (let k = 2; k <= 10; k++) {
        const geo = boardGeometry(k);
        const w = 2 * geo.padX + 3 * geo.cardW + 2 * geo.colGap;
        assertInnerInsideOuter(layoutBoard([5, 3], w, geo));
        assertInnerInsideOuter(layoutBoard([7, 1, 4], w, geo));
      }
    });
  });
});
