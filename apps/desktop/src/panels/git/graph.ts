// Graph 줄 배치와 그리기 도형(spec/02 6.6절). VS Code 소스 제어 그래프(scmHistory)와 같은 규칙이다 — 칸 11 · 줄 22 · 곡선 5 ·
// 점 4. 표지가 있는 커밋에서 그 아래 줄기를 표지 색으로 칠하는 것도 같다. 다른 점은 색뿐이다: 지금 브랜치(VS Code 파랑) 줄기는
// 흰색, 그 원격 짝은 VS Code와 같은 보라, 다른 지역 · 원격 브랜치와 곁가지는 하니스 색과 겹치지 않는 호박 · 초록 · 장미를 돌려 쓴다.
// DOM을 만들지 않고 도형(경로·원)만 돌려줘 시험할 수 있게 한다.
import type { Commit } from './api';

export const WHITE = '#e6e6e6';
/** 지금 브랜치의 원격 짝. VS Code 원격 색(charts.purple #b180d7)의 채도를 35%로 낮췄다. 표지 색(git.css .ref.remote)과 같다. */
export const REMOTE = '#af8ec9';
export const BRANCH_COLORS = ['#d6a557', '#78b073', '#d07a92'];

export const LANE_W = 11;
export const ROW_H = 22;
const CURVE = 5;
const R = 4;
const STROKE = 2;

export interface Lane {
  id: string;
  color: string;
}

export interface GraphRow {
  commit: Commit;
  kind: 'HEAD' | 'node';
  input: Lane[];
  output: Lane[];
}

/** 이 커밋이 가진 표지의 줄기 색: 지금 브랜치가 먼저, 없고 그 원격 짝이 있으면 보라. 다른 브랜치만 있거나 표지가 없으면
 * 정하지 않는다(들어온 줄기 색을 잇거나 곁가지 색을 받는다). */
function refColor(c: Commit): string | undefined {
  if (c.refs.some((r) => r.kind === 'head')) return WHITE;
  return c.refs.some((r) => r.kind === 'upstream') ? REMOTE : undefined;
}

/** 커밋 목록(`--topo-order`, 위가 최신)에 줄을 깐다. `headSha`는 지금 HEAD 커밋. */
export function layoutGraph(commits: Commit[], headSha: string | null): GraphRow[] {
  const rows: GraphRow[] = [];
  let palette = -1;
  for (const p of commits) {
    const input = (rows.at(-1)?.output ?? []).map((l) => ({ ...l }));
    const output: Lane[] = [];
    let merged = false;
    if (p.parents.length > 0) {
      for (const lane of input) {
        if (lane.id === p.sha) {
          if (!merged) {
            output.push({ id: p.parents[0], color: refColor(p) ?? lane.color });
            merged = true;
          }
          continue;
        }
        output.push({ ...lane });
      }
    }
    for (let y = merged ? 1 : 0; y < p.parents.length; y++) {
      let color = y === 0 ? refColor(p) : (() => {
        const w = commits.find((k) => k.sha === p.parents[y]);
        return w ? refColor(w) : undefined;
      })();
      if (!color) {
        palette = (palette + 1) % BRANCH_COLORS.length;
        color = BRANCH_COLORS[palette];
      }
      output.push({ id: p.parents[y], color });
    }
    rows.push({ commit: p, kind: p.sha === headSha ? 'HEAD' : 'node', input, output });
  }
  return rows;
}

/** 점은 바탕색으로 덧칠하지 않는다(패널 바탕이 반투명이라 어떤 색도 어긋난다). VS Code의 '바탕색 테두리 · 구멍'은
 * 칠하지 않은 자리로 남기고, 점 둘레의 줄기는 `cut` 반지름만큼 도려낸다. */
export interface GraphDraw {
  width: number;
  height: number;
  paths: { d: string; color: string }[];
  circles: { cx: number; r: number; fill?: string; stroke?: string; strokeWidth?: number }[];
  cut?: { cx: number; r: number };
}

const vline = (x: number, y1: number, y2: number, color: string) => ({ d: `M ${x} ${y1} V ${y2}`, color });

/** 한 줄의 도형. 점 위치는 `cx`(y는 늘 11). */
export function drawRow(row: GraphRow): GraphDraw {
  const { commit: e, input: t, output: o } = row;
  const paths: GraphDraw['paths'] = [];
  const circles: GraphDraw['circles'] = [];
  const n = t.findIndex((l) => l.id === e.sha);
  const r = n !== -1 ? n : t.length;
  const a = nodeColor(row);
  let c = 0;
  for (let l = 0; l < t.length; l++) {
    const color = t[l].color;
    if (t[l].id === e.sha) {
      if (l !== r) {
        paths.push({ d: `M ${LANE_W * (l + 1)} 0 A ${LANE_W} ${LANE_W} 0 0 1 ${LANE_W * l} ${LANE_W} H ${LANE_W * (r + 1)}`, color });
      } else {
        c++;
      }
    } else if (c < o.length && t[l].id === o[c].id) {
      if (l === c) {
        paths.push(vline(LANE_W * (l + 1), 0, ROW_H, color));
      } else {
        const x = LANE_W * (l + 1);
        const to = LANE_W * (c + 1);
        paths.push({
          d: `M ${x} 0 V 6 A ${CURVE} ${CURVE} 0 0 1 ${x - CURVE} ${ROW_H / 2} H ${to + CURVE} A ${CURVE} ${CURVE} 0 0 0 ${to} ${ROW_H / 2 + CURVE} V ${ROW_H}`,
          color,
        });
      }
      c++;
    }
  }
  for (let l = 1; l < e.parents.length; l++) {
    let u = -1;
    for (let k = o.length - 1; k >= 0; k--) {
      if (o[k].id === e.parents[l]) {
        u = k;
        break;
      }
    }
    if (u === -1) continue;
    paths.push({
      d: `M ${LANE_W * u} ${ROW_H / 2} A ${LANE_W} ${LANE_W} 0 0 1 ${LANE_W * (u + 1)} ${ROW_H} M ${LANE_W * u} ${ROW_H / 2} H ${LANE_W * (r + 1)}`,
      color: o[u].color,
    });
  }
  if (n !== -1) paths.push(vline(LANE_W * (r + 1), 0, ROW_H / 2, t[n].color));
  if (e.parents.length > 0) paths.push(vline(LANE_W * (r + 1), ROW_H / 2, ROW_H, a));
  const cx = LANE_W * (r + 1);
  // VS Code 도형에서 바탕색 부분을 뺀 것: HEAD는 r 4~6 고리, 병합은 r 2 점과 r 4~5 고리, 나머지는 r 4 점.
  // 바깥 바탕색 테두리(굵기 STROKE)까지가 줄기를 도려내는 자리다.
  let outer: number;
  if (row.kind === 'HEAD') {
    outer = R + 3;
    circles.push({ cx, r: R + 1, stroke: a, strokeWidth: STROKE });
  } else if (e.parents.length > 1) {
    outer = R + 2;
    circles.push({ cx, r: R - 2, fill: a });
    circles.push({ cx, r: R + 0.5, stroke: a, strokeWidth: 1 });
  } else {
    outer = R + 1;
    circles.push({ cx, r: R, fill: a });
  }
  const cut = { cx, r: outer + STROKE / 2 };
  return { width: LANE_W * (Math.max(t.length, o.length, 1) + 1), height: ROW_H, paths, circles, cut };
}

/** 커밋 점의 색(그 커밋이 잇는 줄기 색). 다른 지역 · 원격 브랜치 표지도 이 색이다. */
export function nodeColor(row: GraphRow): string {
  const { commit: e, input: t, output: o } = row;
  const n = t.findIndex((l) => l.id === e.sha);
  const r = n !== -1 ? n : t.length;
  return r < o.length ? o[r].color : r < t.length ? t[r].color : WHITE;
}

/** 펼친 커밋의 파일 줄 앞에 그리는 줄기: 그 커밋이 낸 줄마다 세로선 하나. */
export function lanesBelow(row: GraphRow): { width: number; paths: { d: string; color: string }[] } {
  return {
    width: LANE_W * (row.output.length + 1),
    paths: row.output.map((l, i) => vline(LANE_W * (i + 1), 0, ROW_H, l.color)),
  };
}
