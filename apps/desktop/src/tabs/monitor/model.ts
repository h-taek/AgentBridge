// 모니터 탭의 계산(spec/02 6.9절, 목업 10 모니터). DOM·Solid 없이 두어 시험한다.
// 탭 하나는 워크스페이스 하나의 모니터 항목 전부를 그린다. 탭 id를 경로로 정해 워크스페이스마다 한 탭만 생긴다.
import type { LabelValue, MonitorSeries } from '@agentbridge/ui/protocol';
import type { Tab } from '../../state/model';

export interface MonitorData {
  path: string;
}

export function monitorTabId(path: string): string {
  return `monitor:${path}`;
}

export function monitorTab(path: string, title: string): Tab {
  const data: MonitorData = { path };
  return { id: monitorTabId(path), kind: 'monitor', title, data };
}

/** 진행 막대 비율(0~1). 최댓값이 0 이하거나 숫자가 아니면 0, 넘치면 1. */
export function progressRatio(value: number, max: number): number {
  if (!Number.isFinite(value) || !(max > 0)) return 0;
  return Math.min(1, Math.max(0, value / max));
}

/** 도넛 조각 색 단계. 포인트 색 없이 흰색 명도로만 가른다(목업 10). 12조각을 넘으면 처음부터 다시 쓴다. */
export const SHADES = ['#e6e6e6', '#b0b0b0', '#7a7a7a', '#4d4d4d'] as const;

export const DONUT_R = 36;
export const DONUT_C = 2 * Math.PI * DONUT_R;

export interface DonutArc {
  label: string;
  value: number;
  share: number;
  length: number;
  start: number;
  color: string;
}

/**
 * 조각마다 원둘레 안의 길이와 시작 위치를 낸다. 음수 값은 0으로 본다. 합이 0이면 조각이 없다. 아주 큰 값(1e308)의 합이 넘쳐
 * 무한이 돼도 가장 큰 값으로 나눈 몫으로 비율을 내므로 조각이 사라지지 않는다(`total`은 실제 합이라 무한일 수 있다).
 */
export function donutArcs(slices: LabelValue[]): { arcs: DonutArc[]; total: number; approx: string | null } {
  const values = slices.map((s) => (Number.isFinite(s.value) && s.value > 0 ? s.value : 0));
  const total = values.reduce((a, b) => a + b, 0);
  const peak = Math.max(0, ...values);
  const scaled = values.map((v) => (peak > 0 ? v / peak : 0));
  const scaledTotal = scaled.reduce((a, b) => a + b, 0);
  let start = 0;
  const arcs = slices.map((s, i) => {
    const share = scaledTotal > 0 ? scaled[i] / scaledTotal : 0;
    const length = share * DONUT_C;
    const arc = { label: s.label, value: s.value, share, length, start, color: SHADES[i % SHADES.length] };
    start += length;
    return arc;
  });
  // 합이 넘쳐 무한이면 지수 표기로 근사한다(`1.8e+308`을 넘는 값 — 로그로 더해 넘침을 피한다).
  let approx: string | null = null;
  if (!Number.isFinite(total) && peak > 0) {
    const log = Math.log10(peak) + Math.log10(scaledTotal);
    const exp = Math.floor(log);
    approx = `${(10 ** (log - exp)).toFixed(2)}e+${exp}`;
  }
  return { arcs, total, approx };
}

// 꺾은선 그림 칸(목업 svg.line 300×110 안). 왼쪽은 눈금 숫자, 아래는 x 축 이름 자리다.
export const LINE_W = 300;
export const LINE_H = 110;
const PAD = { left: 30, right: 6, top: 8, bottom: 16 };

export interface Range {
  min: number;
  max: number;
}

/** 모든 계열의 점을 한 범위로 본다. 점이 없으면 0~1. */
export function lineRange(series: MonitorSeries[]): { x: Range; y: Range } {
  const x: Range = { min: Infinity, max: -Infinity };
  const y: Range = { min: Infinity, max: -Infinity };
  for (const s of series) {
    for (const [px, py] of s.points) {
      x.min = Math.min(x.min, px);
      x.max = Math.max(x.max, px);
      y.min = Math.min(y.min, py);
      y.max = Math.max(y.max, py);
    }
  }
  if (!Number.isFinite(x.min)) return { x: { min: 0, max: 1 }, y: { min: 0, max: 1 } };
  return { x, y };
}

/** 범위가 한 점이면 그림 가운데에 둔다. 0으로 나누지 않는다. */
export function mapPoint(px: number, py: number, x: Range, y: Range): [number, number] {
  const w = LINE_W - PAD.left - PAD.right;
  const h = LINE_H - PAD.top - PAD.bottom;
  // 절반씩 빼서 범위(max - min)가 넘쳐 무한이 되는 아주 큰 값(±1e308)에서도 비율이 NaN이 되지 않게 한다.
  const frac = (v: number, r: Range) => (r.max > r.min ? (v / 2 - r.min / 2) / (r.max / 2 - r.min / 2) : 0.5);
  const fx = frac(px, x);
  const fy = frac(py, y);
  return [PAD.left + fx * w, PAD.top + (1 - fy) * h];
}

export const LINE_PAD = PAD;

/** 계열 i의 선 색과 점선. 흰색 명도 세 단계에 실선·점선을 더해 여섯 계열을 가른다. */
export function seriesStyle(i: number): { color: string; dash: string | undefined } {
  return { color: SHADES[i % 3], dash: i >= 3 ? '4 3' : undefined };
}

export const BAR_W = 300;
export const BAR_H = 132;
export const BAR_TOP = 14;
export const BAR_BASE = 118;

/** 막대 높이 비율(0~1). 모두 0이거나 음수면 0이다. */
export function barRatios(values: number[]): number[] {
  const clean = values.map((v) => (Number.isFinite(v) && v > 0 ? v : 0));
  const max = Math.max(0, ...clean);
  return clean.map((v) => (max > 0 ? v / max : 0));
}

export type Ago = { kind: 'now' } | { kind: 'minutes'; n: number } | { kind: 'hours'; n: number } | { kind: 'date'; date: Date };

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/**
 * 마지막으로 바뀐 시각을 상대로 낸다: 1분 안 '방금', 1시간 안 'N분 전', 하루 안 'N시간 전', 그 뒤는 날짜.
 * 읽히지 않는 시각은 null이다. 미래 시각(시계 어긋남)은 '방금'으로 본다.
 */
export function ago(iso: string, now: number): Ago | null {
  const then = Date.parse(iso);
  if (Number.isNaN(then)) return null;
  const diff = now - then;
  if (diff < MINUTE) return { kind: 'now' };
  if (diff < HOUR) return { kind: 'minutes', n: Math.floor(diff / MINUTE) };
  if (diff < DAY) return { kind: 'hours', n: Math.floor(diff / HOUR) };
  return { kind: 'date', date: new Date(then) };
}

/** 저장된 탭 데이터가 되살릴 수 있는 모양인지. 경로가 빈 글이면 버린다. */
export function restoreMonitorData(json: unknown): MonitorData | null {
  const d = json as { path?: unknown } | null;
  return d && typeof d.path === 'string' && d.path !== '' ? { path: d.path } : null;
}
