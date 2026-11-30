import { strict as assert } from 'assert';
import {
  columns,
  snakeCell,
  layoutDeck,
  cardContentHeight,
  CARD_CONTENT,
  DECK_GEOMETRY,
  LABEL_INSET,
  SPRITE_W,
  type DeckLayout,
  type Rect,
} from '../src/webview/deckLayout';

const g = DECK_GEOMETRY;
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
const ex = g.colGap / 2 - 1.5;
const ey = g.rowGap / 2 - 2.5;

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

// 박스마다 안쪽 사각형이 그 박스의 바깥 사각형들 안에 드는지. deck.ts는 바깥을 다 그린 뒤 안쪽을
// 덮으므로, 안쪽이 바깥을 벗어나면 이웃 박스의 테두리를 지운다.
function assertInnerInsideOuter(l: DeckLayout): void {
  l.boxes.forEach((box, i) => {
    for (const inner of box.inner) {
      for (const [x, y] of samples(inner)) {
        assert.ok(box.outer.some((o) => contains(o, x, y)), `box ${i} inner ${inner} point ${x},${y}`);
      }
    }
  });
}

describe('deckLayout', () => {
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
    it('layoutDeck은 바깥 여백을 빼고 열을 센다', () => {
      assert.equal(layoutDeck([1], widthFor(3)).cols, 3);
      assert.equal(layoutDeck([1], widthFor(3) - 1).cols, 2);
      assert.equal(layoutDeck([1], 10).cols, 1);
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
      const l = layoutDeck([4], widthFor(3));
      const fourth = l.cells[3];
      assert.equal(fourth.x, g.padX + 2 * (g.cardW + g.colGap));
      assert.equal(fourth.y, g.padTop + (g.cardH + g.rowGap));
    });
  });

  describe('워크스페이스 박스', () => {
    // 3열에 다섯 장 + 세 장: 앞은 ㄱ자(0줄 셋, 1줄 오른쪽 둘), 뒤는 ㄴ자(1줄 왼쪽 하나, 2줄 앞 둘).
    const l = layoutDeck([5, 3], widthFor(3));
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

    it('이름표는 각 워크스페이스 첫 칸의 위 테두리에 있다', () => {
      const firstA = l.cells.find((c) => c.group === 0)!;
      const firstB = l.cells.find((c) => c.group === 1)!;
      assert.deepEqual([a.label.x, a.label.y], [firstA.x - ex + 5, firstA.y - ey]);
      assert.deepEqual([b.label.x, b.label.y], [firstB.x - ex + 5, firstB.y - ey]);
      // 위 테두리 = 첫 칸 바깥 사각형의 윗변
      assert.equal(a.outer[0][1], a.label.y);
    });
  });

  describe('이름표 최대 폭 — 박스 첫 줄 폭에서 안쪽 여백을 뺀 만큼', () => {
    it('첫 줄을 다 차지하면 그 줄 끝까지다', () => {
      const [a] = layoutDeck([5, 3], widthFor(3)).boxes;
      const rowRight = g.padX + 3 * g.cardW + 2 * g.colGap + ex;
      assert.equal(a.label.maxW, rowRight - LABEL_INSET - a.label.x);
      // 이름표 왼쪽 끝이 모서리에서 들어간 만큼 오른쪽도 남는다 = 박스 첫 줄 폭 - 양쪽 여백
      assert.equal(a.label.maxW, 3 * g.cardW + 2 * g.colGap + 2 * ex - 2 * LABEL_INSET);
    });
    it('첫 줄에 한 칸뿐이면 그 칸 폭까지다', () => {
      const [, b] = layoutDeck([5, 3], widthFor(3)).boxes;
      assert.equal(b.label.maxW, g.cardW + 2 * ex - 2 * LABEL_INSET);
    });
    it('홀수 줄에서 시작하면 첫 칸이 그 줄의 오른쪽 끝이라 첫 칸 폭까지다', () => {
      const l = layoutDeck([3, 2], widthFor(3));
      const b = l.boxes[1];
      const first = l.cells.find((c) => c.group === 1)!;
      assert.deepEqual([first.r, first.c], [1, 2]);
      assert.equal(b.label.maxW, g.cardW + 2 * ex - 2 * LABEL_INSET);
      assert.ok(b.label.x + b.label.maxW <= first.x + g.cardW + ex);
    });
    it('카드가 없는 워크스페이스는 0이다', () => {
      assert.equal(layoutDeck([0], widthFor(3)).boxes[0].label.maxW, 0);
    });
  });

  describe('경계 배치', () => {
    it('카드 한 장', () => {
      const l = layoutDeck([1], widthFor(3));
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
      const l = layoutDeck([3], 10);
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
      const l = layoutDeck([3, 2], widthFor(3));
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
      assertInnerInsideOuter(layoutDeck([5, 3], widthFor(3)));
      assertInnerInsideOuter(layoutDeck([3, 2], widthFor(3)));
      assertInnerInsideOuter(layoutDeck([7, 1, 4], widthFor(2)));
      assertInnerInsideOuter(layoutDeck([3], 10));
      assertInnerInsideOuter(layoutDeck([1], widthFor(3)));
    });
  });

  describe('카드 안 내용', () => {
    it('세로로 카드 안에 여유를 두고 든다', () => {
      const margin = g.cardH - cardContentHeight();
      assert.ok(margin >= 2, `여유 ${margin}px`);
    });
    it('가로로 스프라이트가 카드 안에 든다', () => {
      const k = CARD_CONTENT;
      assert.ok(SPRITE_W * k.spriteScale + 2 * k.padX + 2 * k.border <= g.cardW);
    });
  });

  it('카드가 없으면 높이가 0이다', () => {
    const l = layoutDeck([], widthFor(3));
    assert.equal(l.height, 0);
    assert.deepEqual(l.cells, []);
  });
});
