// 긴 목록의 자리 셈(virtual.tsx).
import { describe, expect, it } from 'vitest';
import { Measured, scale } from './virtual';

describe('scale', () => {
  // 잡는 결함: 웹 엔진이 그릴 수 있는 높이를 넘는 목록에서 끝까지 내려가지 못하거나, 막대를 끈 자리와 보이는 줄이 어긋난다.
  it('reaches both ends and never goes backwards', () => {
    const total = 250_000_000;
    const { height, toScroll, toList } = scale(total, 900);
    expect(height).toBeLessThan(2 ** 25);
    expect([toList(0), toList(height - 900)]).toEqual([0, total - 900]);
    // 끝 가까이에서는 휠 1px이 1px이라 마지막 줄까지 걸리지 않고 간다.
    expect(toScroll(total - 900) - toScroll(total - 1000)).toBeCloseTo(100);
    for (let y = 0, before = -1; y < total - 900; y += 9_999_999) {
      expect(toScroll(y)).toBeGreaterThan(before);
      expect(toList(toScroll(y))).toBeCloseTo(y, 3);
      before = toScroll(y);
    }
  });
});

describe('Measured', () => {
  // 잡는 결함: 그려 보고 높이를 고친 뒤 항목의 자리가 어긋나 다른 토막이 보이거나 사이가 벌어진다.
  it('keeps positions right as heights are measured', () => {
    const m = new Measured(5, () => 10);
    m.set(1, 100);
    m.set(3, 1);
    expect([0, 1, 2, 3, 4, 5].map((i) => m.topOf(i))).toEqual([0, 10, 110, 120, 121, 131]);
    expect(m.total).toBe(131);
    expect([0, 9, 10, 109, 110, 120, 121, 130, 999].map((y) => m.at(y))).toEqual([0, 0, 1, 1, 2, 3, 4, 4, 4]);
  });
});
