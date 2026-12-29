// 로컬 그래프의 배치(spec/02 6.13절): 고른 파일의 원 안에 함수를 놓고, 이어진 파일을 둘레에, 나머지를 그 바깥에 둔다.
// 좌표는 고른 파일을 가운데(0, 0)로 한 것이다.
import type { GraphFileResult } from '@ergane/ui/protocol';

/** 함수의 옆 간격. */
export const COLUMN = 92;
/** 위아래 간격. 단계가 많아 옆으로 길면 원을 채우도록 벌린다. */
const ROW = { min: 54, max: 78 };
/** 원 둘레와 이어진 파일 사이, 둘레의 파일 이름이 겹치지 않는 거리. 원이 크면 작게 보이므로 그만큼 벌린다. */
const gaps = (radius: number) => ({ out: Math.max(76, radius * 0.22), beside: Math.max(62, radius * 0.18) });

/** 가장 큰 값. 함수가 수만 개여도 되게 인자로 펼치지 않는다. */
const most = (list: readonly number[]) => list.reduce((a, b) => Math.max(a, b), 0);

export interface LocalLayout {
  /** 원의 반지름. */
  radius: number;
  /** 함수의 자리. `functions`와 순번이 같다. */
  functions: { x: number; y: number }[];
  /** 이어진 파일의 자리. */
  around: Map<string, { x: number; y: number }>;
  /** 이어진 파일 사이의 거리. */
  beside: number;
  /** 나머지 파일이 이보다 안쪽에 오지 않는다. */
  outside: number;
}

/** 부르는 함수가 왼쪽에 오게 단계를 매긴다. 서로 부르는 것은 먼저 만난 방향만 본다. */
export function layers(count: number, calls: readonly { from: number; to: number }[]): number[] {
  const next: number[][] = Array.from({ length: count }, () => []);
  const incoming = new Array<number>(count).fill(0);
  for (const c of calls) {
    if (c.from === c.to) continue;
    next[c.from].push(c.to);
    incoming[c.to]++;
  }
  const state = new Uint8Array(count);
  const order: number[] = [];
  const kept: number[][] = next.map(() => []);
  const visit = (root: number) => {
    const path: [number, number][] = [[root, 0]];
    state[root] = 1;
    while (path.length) {
      const top = path[path.length - 1];
      const to = next[top[0]][top[1]++];
      if (to === undefined) {
        state[top[0]] = 2;
        order.push(top[0]);
        path.pop();
      } else if (state[to] !== 1) {
        kept[top[0]].push(to);
        if (state[to] === 0) {
          state[to] = 1;
          path.push([to, 0]);
        }
      }
    }
  };
  // 아무도 부르지 않는 함수에서 시작한다. 남는 것은 서로 부르기만 하는 묶음이다.
  for (let i = 0; i < count; i++) if (incoming[i] === 0) visit(i);
  for (let i = 0; i < count; i++) if (state[i] === 0) visit(i);
  const layer = new Array<number>(count).fill(0);
  for (const from of order.reverse()) for (const to of kept[from]) layer[to] = Math.max(layer[to], layer[from] + 1);
  return layer;
}

export function localLayout(file: GraphFileResult, direction: (path: string) => number): LocalLayout {
  const { functions, calls, links } = file;
  const n = functions.length;
  const tied = new Set(calls.flatMap((c) => [c.from, c.to]));
  const layer = layers(n, calls);
  const last = most(layer);
  // 안에서 부르고 불리는 것이 없는 함수는 맨 오른쪽에 모은다.
  const columnOf = (i: number) => (tied.has(i) ? layer[i] : last + (tied.size ? 1 : 0));
  const columns: number[][] = [];
  for (let i = 0; i < n; i++) (columns[columnOf(i)] ??= []).push(i);

  // 한 줄이 길면 옆으로 나눠 원에 가깝게 만든다.
  const callers: number[][] = functions.map(() => []);
  for (const c of calls) callers[c.to].push(c.from);
  const tall = Math.max(3, Math.ceil(Math.sqrt(n * 1.7)));
  const order = new Map<number, number>();
  const lines: number[][] = [];
  for (const column of columns) {
    if (!column) continue;
    // 부르는 함수 옆에 오게 줄을 세운다.
    const want = (i: number) => {
      const from = callers[i].flatMap((c) => order.get(c) ?? []);
      return from.length ? from.reduce((a, b) => a + b, 0) / from.length : functions[i].line / 1e6;
    };
    const wanted = new Map(column.map((i) => [i, want(i)]));
    column.sort((a, b) => wanted.get(a)! - wanted.get(b)! || a - b);
    const parts = Math.ceil(column.length / tall);
    const each = Math.ceil(column.length / parts);
    for (let p = 0; p < parts; p++) {
      const line = column.slice(p * each, (p + 1) * each);
      line.forEach((i, k) => order.set(i, k - (line.length - 1) / 2));
      lines.push(line);
    }
  }
  const row = Math.min(ROW.max, Math.max(ROW.min, (lines.length * COLUMN) / Math.max(1, most(lines.map((l) => l.length)))));
  const spots = functions.map(() => ({ x: 0, y: 0 }));
  lines.forEach((line, c) => {
    line.forEach((i, k) => {
      // 옆 줄의 이름과 겹치지 않게 한 줄씩 어긋나게 놓는다.
      const shift = lines.length > 1 ? (c % 2 ? row / 5 : -row / 5) : 0;
      spots[i] = { x: (c - (lines.length - 1) / 2) * COLUMN, y: (k - (line.length - 1) / 2) * row + shift };
    });
  });
  const reach = most(spots.map((s) => Math.hypot(s.x, s.y)));
  const radius = Math.max(90, reach + 48);

  const { out, beside } = gaps(radius);
  // 이어진 파일은 관계된 함수 쪽 둘레에 둔다.
  const sides = new Map<string, { x: number; y: number }>();
  for (const l of links) {
    const s = sides.get(l.path) ?? { x: 0, y: 0 };
    if (l.function !== undefined) {
      s.x += spots[l.function].x;
      s.y += spots[l.function].y;
    }
    sides.set(l.path, s);
  }
  const ringed = [...sides]
    .map(([path, s]) => ({ path, angle: Math.hypot(s.x, s.y) > 1 ? Math.atan2(s.y, s.x) : direction(path) }))
    .sort((a, b) => a.angle - b.angle || (a.path < b.path ? -1 : 1));
  // 한 바퀴에 다 들어가지 않으면 바깥 바퀴에도 놓는다.
  let rings = 1;
  const room = (r: number) => Math.floor((2 * Math.PI * (radius + out * (r + 1))) / beside);
  for (let all = room(0); all < ringed.length; all += room(rings - 1)) rings++;
  const around = new Map<string, { x: number; y: number }>();
  for (let r = 0; r < rings; r++) {
    const here = ringed.filter((_, i) => i % rings === r);
    const at = radius + out * (r + 1);
    const angles = spread(here.map((x) => x.angle), Math.min((2 * Math.PI) / here.length, beside / at));
    here.forEach((x, i) => around.set(x.path, { x: at * Math.cos(angles[i]), y: at * Math.sin(angles[i]) }));
  }
  return { radius, functions: spots, around, beside, outside: radius + out * (rings + 0.8) };
}

/** 차례로 놓인 각도를 서로 `gap`만큼은 떨어지게 벌린다. 되도록 원래 자리에 둔다. */
export function spread(angles: readonly number[], gap: number): number[] {
  const n = angles.length;
  const out = [...angles];
  if (n < 2) return out;
  for (let pass = 0; pass < 200; pass++) {
    let moved = false;
    for (let i = 0; i < n; i++) {
      const j = (i + 1) % n;
      const between = out[j] + (j === 0 ? 2 * Math.PI : 0) - out[i];
      if (between >= gap - 1e-4) continue;
      out[i] -= (gap - between) / 2;
      out[j] += (gap - between) / 2;
      moved = true;
    }
    if (!moved) return out;
  }
  // 거의 꽉 찬 둘레에서는 되풀이가 끝나지 않는다. 고르게 놓는다.
  return out.map((_, i) => angles[0] + (2 * Math.PI * i) / n);
}
