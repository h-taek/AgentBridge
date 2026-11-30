import { strict as assert } from 'assert';
import { columns, snakeCell, layoutDeck, DECK_GEOMETRY, type Rect } from '../src/webview/deckLayout';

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
      const ex = g.colGap / 2 - 1.5;
      const ey = g.rowGap / 2 - 2.5;
      const firstA = l.cells.find((c) => c.group === 0)!;
      const firstB = l.cells.find((c) => c.group === 1)!;
      assert.deepEqual(a.label, { x: firstA.x - ex + 5, y: firstA.y - ey });
      assert.deepEqual(b.label, { x: firstB.x - ex + 5, y: firstB.y - ey });
      // 위 테두리 = 첫 칸 바깥 사각형의 윗변
      assert.equal(a.outer[0][1], a.label.y);
    });
  });

  it('카드가 없으면 높이가 0이다', () => {
    const l = layoutDeck([], widthFor(3));
    assert.equal(l.height, 0);
    assert.deepEqual(l.cells, []);
  });
});
