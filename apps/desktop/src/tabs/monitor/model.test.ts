import { describe, expect, it } from 'vitest';
import {
  DONUT_C,
  ago,
  barRatios,
  donutArcs,
  lineRange,
  mapPoint,
  monitorTabId,
  progressRatio,
  restoreMonitorData,
  seriesStyle,
} from './model';

describe('progressRatio', () => {
  // 잡는 결함: 최댓값 0에서 0으로 나눠 NaN·Infinity가 막대 폭으로 나간다.
  it('gives 0 for a zero or invalid maximum instead of dividing by it', () => {
    expect(progressRatio(5, 0)).toBe(0);
    expect(progressRatio(5, -3)).toBe(0);
    expect(progressRatio(Number.NaN, 10)).toBe(0);
  });

  // 잡는 결함: 값이 최댓값을 넘거나 음수일 때 막대가 칸 밖으로 나간다.
  it('clamps to 0..1 and keeps the mockup ratio (7.2 / 12.4 ≈ 58%)', () => {
    expect(progressRatio(15, 10)).toBe(1);
    expect(progressRatio(-2, 10)).toBe(0);
    expect(Math.round(progressRatio(7.2, 12.4) * 100)).toBe(58);
  });
});

describe('donutArcs', () => {
  // 잡는 결함: 조각 길이의 합이 원둘레와 어긋나 마지막 조각이 빈 틈을 남기거나 겹친다.
  it('lays the slices end to end around the full circumference', () => {
    const { arcs, total } = donutArcs([
      { label: 'a', value: 1 },
      { label: 'b', value: 2 },
      { label: 'c', value: 1 },
    ]);
    expect(total).toBe(4);
    const sum = arcs.reduce((acc, arc) => acc + arc.length, 0);
    expect(sum).toBeCloseTo(DONUT_C, 6);
    expect(arcs[1].start).toBeCloseTo(arcs[0].length, 6);
  });

  // 잡는 결함: 음수나 합 0에서 NaN 길이가 나가 원이 깨진다.
  it('treats negative values as 0 and draws nothing when the total is 0', () => {
    const neg = donutArcs([{ label: 'x', value: -4 }, { label: 'y', value: 2 }]);
    expect(neg.arcs[0].length).toBe(0);
    expect(neg.arcs[1].length).toBeCloseTo(DONUT_C, 6);
    const zero = donutArcs([{ label: 'x', value: 0 }]);
    expect(zero.total).toBe(0);
    expect(Number.isNaN(zero.arcs[0].length)).toBe(false);
    expect(zero.arcs[0].length).toBe(0);
  });

  // 잡는 결함: 아주 큰 값(1e308 둘)의 합이 넘쳐 무한이 되고 비율이 0이 돼 조각이 모두 사라진다.
  it('keeps the slices drawn when the values are so large that their sum overflows', () => {
    const { arcs } = donutArcs([{ label: 'a', value: 1e308 }, { label: 'b', value: 1e308 }]);
    expect(arcs[0].length).toBeCloseTo(DONUT_C / 2, 6);
    expect(arcs[1].length).toBeCloseTo(DONUT_C / 2, 6);
  });

  // 잡는 결함: 합이 넘쳐 도넛 가운데 합계가 '∞'로 나온다(실제 값은 유한한 두 수의 합이다). 지수 표기로 근사한다.
  it('shows an approximate exponent total instead of infinity when the sum overflows', () => {
    const { total, approx } = donutArcs([{ label: 'a', value: 1e308 }, { label: 'b', value: 1e308 }]);
    expect(total).toBe(Infinity);
    expect(approx).toBe('2.00e+308');
    expect(donutArcs([{ label: 'a', value: 3 }]).approx).toBeNull();
  });

  // 잡는 결함: 이웃한 두 조각이 같은 명도라 경계가 보이지 않는다.
  it('gives neighbouring slices different shades', () => {
    const slices = Array.from({ length: 12 }, (_, i) => ({ label: `s${i}`, value: 1 }));
    const { arcs } = donutArcs(slices);
    for (let i = 1; i < arcs.length; i++) expect(arcs[i].color).not.toBe(arcs[i - 1].color);
  });
});

describe('line scale', () => {
  // 잡는 결함: 점이 없을 때 범위가 Infinity로 남아 좌표가 NaN이 된다.
  it('falls back to 0..1 when there are no points', () => {
    expect(lineRange([{ label: 'a', points: [] }])).toEqual({ x: { min: 0, max: 1 }, y: { min: 0, max: 1 } });
  });

  // 잡는 결함: 모든 점의 값이 같을 때 0으로 나눠 그림이 NaN이 된다. 가운데에 놓여야 한다.
  it('centres a flat series instead of dividing by a zero range', () => {
    const range = lineRange([{ label: 'a', points: [[3, 7], [3, 7]] }]);
    const [px, py] = mapPoint(3, 7, range.x, range.y);
    expect(Number.isFinite(px) && Number.isFinite(py)).toBe(true);
  });
});

// 잡는 결함: 범위(max - min)가 넘쳐 무한이 되는 아주 큰 값(±1e308)에서 좌표가 NaN이 돼 선이 사라진다.
describe('line scale at extreme values', () => {
  it('maps ±1e308 to finite coordinates inside the drawing area', () => {
    const range = lineRange([{ label: 'a', points: [[-1e308, -1e308], [1e308, 1e308]] }]);
    const [x0, y0] = mapPoint(-1e308, -1e308, range.x, range.y);
    const [x1, y1] = mapPoint(1e308, 1e308, range.x, range.y);
    for (const v of [x0, y0, x1, y1]) expect(Number.isFinite(v)).toBe(true);
    expect(x1).toBeGreaterThan(x0);
    expect(y1).toBeLessThan(y0); // 위로 갈수록 y 좌표는 작다
  });
});

describe('seriesStyle', () => {
  // 잡는 결함: 여섯 계열 중 두 개가 같은 색과 선 모양이라 범례로 가를 수 없다.
  it('gives all six series a distinct colour and dash pair', () => {
    const keys = Array.from({ length: 6 }, (_, i) => {
      const s = seriesStyle(i);
      return `${s.color}|${s.dash ?? 'solid'}`;
    });
    expect(new Set(keys).size).toBe(6);
  });
});

describe('barRatios', () => {
  // 잡는 결함: 모두 0인 막대에서 0으로 나눠 높이가 NaN이 된다. 음수는 0으로 본다.
  it('gives zero heights for an all-zero or negative set and scales the largest to 1', () => {
    expect(barRatios([0, 0])).toEqual([0, 0]);
    expect(barRatios([-1, 0])).toEqual([0, 0]);
    expect(barRatios([2, 4])).toEqual([0.5, 1]);
  });
});

describe('ago', () => {
  const now = Date.parse('2026-12-17T12:00:00Z');

  // 잡는 결함: 상대 시각 경계가 한 단위씩 밀려 '방금'이 '5분 전'으로 나간다.
  it('uses just now, minutes, hours, then a date at the 1 minute, 1 hour and 24 hour boundaries', () => {
    expect(ago(new Date(now - 30_000).toISOString(), now)).toEqual({ kind: 'now' });
    expect(ago(new Date(now - 5 * 60_000).toISOString(), now)).toEqual({ kind: 'minutes', n: 5 });
    expect(ago(new Date(now - 2 * 3_600_000).toISOString(), now)).toEqual({ kind: 'hours', n: 2 });
    expect(ago(new Date(now - 25 * 3_600_000).toISOString(), now)?.kind).toBe('date');
  });

  // 잡는 결함: 시계가 어긋나 미래 시각이 오면 음수 분이 나온다. 읽히지 않는 시각은 빈 값이다.
  it('treats future times as just now and rejects unreadable times', () => {
    expect(ago(new Date(now + 60_000).toISOString(), now)).toEqual({ kind: 'now' });
    expect(ago('not-a-date', now)).toBeNull();
  });
});

describe('monitor tab identity', () => {
  // 잡는 결함: 같은 워크스페이스에서 탭을 두 번 열어 탭이 둘 생긴다(id가 경로에 묶이지 않음).
  it('keys the tab by workspace path so one workspace keeps one tab', () => {
    expect(monitorTabId('/a')).toBe(monitorTabId('/a'));
    expect(monitorTabId('/a')).not.toBe(monitorTabId('/b'));
  });

  // 잡는 결함: 경로가 없는 저장 데이터를 되살려 빈 경로로 core를 부른다.
  it('drops saved data without a usable path', () => {
    expect(restoreMonitorData({ path: '' })).toBeNull();
    expect(restoreMonitorData(null)).toBeNull();
    expect(restoreMonitorData({ path: '/ws' })).toEqual({ path: '/ws' });
  });
});
