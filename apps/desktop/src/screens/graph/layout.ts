// 전체 그래프의 배치(spec/02 6.13절): 밀어내기 · 이어진 것 당기기 · 같은 폴더 당기기. 화면을 막지 않게 worker.ts에서 돈다.
// 밀어내기는 사분 나무로 먼 점들을 하나로 묶어 센다(파일이 수만 개여도 끝난다).

export interface LayoutInput {
  /** 파일의 폴더 번호. 파일 수가 이 길이다. */
  folders: Int32Array;
  /** 이어진 두 파일의 순번을 번갈아 담은 것. */
  links: Int32Array;
  /** 이미 자리가 있는 파일의 x, y. 새 파일은 NaN이다. 없으면 처음부터 놓는다. */
  kept?: Float32Array;
}

/** 이어진 파일이 자기 크기만큼 차지하는 거리. */
const SPACING = 16;
const REPULSION = 42;
/** 이 비율보다 멀면 묶음 하나로 센다. */
const THETA = 0.9;
const TICKS = 300;
/** 점을 끄는 동안의 세기와, 놓은 뒤 한 번에 식는 비율. 이보다 식으면 멈춘다. */
const DRAG_HEAT = 0.3;
const COOLING = 0.023;
const COLD = 0.002;
/** 끌기 전의 자리로 당기는 세기. 없으면 끌지 않은 곳까지 흘러간다. */
const HOMING = 0.1;

export interface Layout {
  /** 파일의 x, y를 번갈아 담은 것. */
  at: Float32Array;
  /** 한 번 나아간다. 남은 일이 있으면 참이다. */
  step(): boolean;
  /** 파일 하나를 그 자리에 붙든다. 이어진 파일이 끌려온다. */
  hold(index: number, x: number, y: number): void;
  /** 붙든 것을 놓는다. 서서히 멈춘다. */
  release(): void;
}

/** 배치를 조금씩 나아가게 하는 계산. */
export function createLayout(input: LayoutInput): Layout {
  const n = input.folders.length;
  const { folders, links, kept } = input;
  const at = new Float32Array(n * 2);
  const v = new Float32Array(n * 2);
  const degree = new Int32Array(n);
  for (const i of links) degree[i]++;

  // 폴더 차례대로 해바라기 씨 모양으로 놓는다. 같은 입력이면 늘 같은 그림이 된다.
  const linked = [...degree.keys()].filter((i) => degree[i] > 0).sort((a, b) => folders[a] - folders[b] || a - b);
  const loose = [...degree.keys()].filter((i) => degree[i] === 0).sort((a, b) => folders[a] - folders[b] || a - b);
  linked.forEach((i, k) => {
    const r = SPACING * Math.sqrt(k + 0.5);
    const a = k * Math.PI * (3 - Math.sqrt(5));
    at[i * 2] = r * Math.cos(a);
    at[i * 2 + 1] = r * Math.sin(a);
  });

  const fixed = new Uint8Array(n);
  if (kept) {
    const near = new Map<number, number[]>();
    for (let k = 0; k < links.length; k += 2) {
      for (const [a, b] of [[links[k], links[k + 1]], [links[k + 1], links[k]]]) {
        const list = near.get(a);
        if (list) list.push(b);
        else near.set(a, [b]);
      }
    }
    const mates = new Map<number, number>();
    for (let i = 0; i < n; i++) {
      if (Number.isNaN(kept[i * 2])) continue;
      fixed[i] = 1;
      at[i * 2] = kept[i * 2];
      at[i * 2 + 1] = kept[i * 2 + 1];
      mates.set(folders[i], i);
    }
    // 새 파일은 이어진 파일이나 같은 폴더의 파일 옆에서 시작한다.
    for (let i = 0; i < n; i++) {
      if (fixed[i]) continue;
      const by = near.get(i)?.find((j) => fixed[j]) ?? mates.get(folders[i]);
      if (by === undefined) continue;
      at[i * 2] = at[by * 2] + SPACING * Math.cos(i);
      at[i * 2 + 1] = at[by * 2 + 1] + SPACING * Math.sin(i);
    }
  }
  let moving = linked.filter((i) => !fixed[i]);
  const total = kept && moving.length < linked.length ? TICKS / 3 : TICKS;

  const sumX = new Map<number, number>();
  const sumY = new Map<number, number>();
  const count = new Map<number, number>();
  for (const i of linked) count.set(folders[i], (count.get(folders[i]) ?? 0) + 1);

  /** 끌기 전의 자리와 거기서 받던 힘. 그 힘만큼 빼서, 끌지 않은 곳은 제자리에 머물고 놓으면 그 자리로 돌아간다. */
  let home = at;
  let rest: Float32Array | null = null;

  /** 처음 배치는 곧 갈 자리를 보고 당겨 빨리 자리를 잡는다. 끌 때는 지금 자리만 본다. 그래야 `rest`를 뺀 힘이 제자리에서 0이다. */
  let ahead = 1;

  /** 힘을 속도에 더한다. */
  function push(alpha: number): void {
    for (let k = 0; k < links.length; k += 2) {
      const a = links[k];
      const b = links[k + 1];
      const dx = at[b * 2] - at[a * 2] + (v[b * 2] - v[a * 2]) * ahead || 1e-3;
      const dy = at[b * 2 + 1] - at[a * 2 + 1] + (v[b * 2 + 1] - v[a * 2 + 1]) * ahead || 1e-3;
      const d = Math.hypot(dx, dy);
      // 여러 파일이 쓰는 파일이 이웃을 한 점으로 끌어모으지 않게, 이어진 것이 적은 쪽이 더 움직인다.
      const pull = ((d - SPACING * 1.8) / d) * alpha * (0.7 / Math.min(degree[a], degree[b]));
      const share = degree[a] / (degree[a] + degree[b]);
      v[b * 2] -= dx * pull * share;
      v[b * 2 + 1] -= dy * pull * share;
      v[a * 2] += dx * pull * (1 - share);
      v[a * 2 + 1] += dy * pull * (1 - share);
    }
    sumX.clear();
    sumY.clear();
    for (const i of linked) {
      const f = folders[i];
      sumX.set(f, (sumX.get(f) ?? 0) + at[i * 2]);
      sumY.set(f, (sumY.get(f) ?? 0) + at[i * 2 + 1]);
    }
    const tree = buildTree(at, linked);
    for (const i of moving) {
      const f = folders[i];
      const m = count.get(f)!;
      v[i * 2] += (sumX.get(f)! / m - at[i * 2]) * 0.08 * alpha - at[i * 2] * 0.02 * alpha;
      v[i * 2 + 1] += (sumY.get(f)! / m - at[i * 2 + 1]) * 0.08 * alpha - at[i * 2 + 1] * 0.02 * alpha;
      repel(tree, at, v, i, REPULSION * alpha);
    }
  }

  function tick(alpha: number): void {
    push(alpha);
    if (rest) for (const i of moving) {
      v[i * 2] -= (rest[i * 2] + (at[i * 2] - home[i * 2]) * HOMING) * alpha;
      v[i * 2 + 1] -= (rest[i * 2 + 1] + (at[i * 2 + 1] - home[i * 2 + 1]) * HOMING) * alpha;
    }
    for (const i of moving) {
      v[i * 2] *= 0.6;
      v[i * 2 + 1] *= 0.6;
      at[i * 2] += v[i * 2];
      at[i * 2 + 1] += v[i * 2 + 1];
    }
    // 움직이지 않는 파일이 받은 힘은 버린다.
    if (moving.length < linked.length) for (const i of linked) if (fixed[i]) v[i * 2] = v[i * 2 + 1] = 0;
  }

  /** 이어진 곳이 없는 파일은 나머지를 둘러싼 고리에 폴더 차례로 놓는다. */
  function ring(): void {
    let edge = SPACING * 3;
    for (const i of linked) edge = Math.max(edge, Math.hypot(at[i * 2], at[i * 2 + 1]));
    let k = 0;
    for (let r = linked.length ? edge + SPACING * 2.5 : SPACING; k < loose.length; r += SPACING) {
      const room = Math.max(1, Math.floor((2 * Math.PI * r) / SPACING));
      const here = Math.min(room, loose.length - k);
      for (let j = 0; j < here; j++, k++) {
        const i = loose[k];
        if (fixed[i]) continue;
        const a = (2 * Math.PI * j) / here - Math.PI / 2;
        at[i * 2] = r * Math.cos(a);
        at[i * 2 + 1] = r * Math.sin(a);
      }
    }
  }

  let done = moving.length === 0 ? total : 0;
  let held: { index: number; x: number; y: number } | null = null;
  let heat = 0;
  const pin = () => {
    if (!held) return;
    at[held.index * 2] = held.x;
    at[held.index * 2 + 1] = held.y;
    v[held.index * 2] = v[held.index * 2 + 1] = 0;
  };
  ring();
  return {
    at,
    step() {
      if (done < total) {
        tick(Math.pow(0.001, done / total));
        ring();
        done++;
        pin();
        return done < total || held !== null;
      }
      if (!held && heat < COLD) return false;
      heat += ((held ? DRAG_HEAT : 0) - heat) * COOLING;
      tick(heat);
      pin();
      if (held || heat >= COLD) return true;
      heat = 0;
      v.fill(0);
      return false;
    },
    hold(index, x, y) {
      held = { index, x, y };
      if (done < total) return;
      if (heat === 0) {
        moving = linked;
        fixed.fill(0);
        v.fill(0);
        ahead = 0;
        push(1);
        rest = v.slice();
        home = at.slice();
        v.fill(0);
      }
      heat = Math.max(heat, DRAG_HEAT);
    },
    release() {
      held = null;
    },
  };
}

// ─── 사분 나무 ───

interface Tree {
  /** 칸마다 자식 넷의 번호(0은 없음). 칸 0은 뿌리다. */
  kids: number[];
  /** 칸마다 든 점의 수와 가운데. */
  mass: number[];
  x: number[];
  y: number[];
  size: number;
}

function buildTree(at: Float32Array, points: readonly number[]): Tree {
  let x0 = Infinity;
  let y0 = Infinity;
  let x1 = -Infinity;
  let y1 = -Infinity;
  for (const i of points) {
    x0 = Math.min(x0, at[i * 2]);
    x1 = Math.max(x1, at[i * 2]);
    y0 = Math.min(y0, at[i * 2 + 1]);
    y1 = Math.max(y1, at[i * 2 + 1]);
  }
  const size = Math.max(x1 - x0, y1 - y0, 1);
  const t: Tree = { kids: [0, 0, 0, 0], mass: [0], x: [0], y: [0], size };
  for (const i of points) {
    const px = at[i * 2];
    const py = at[i * 2 + 1];
    let cell = 0;
    let cx = x0;
    let cy = y0;
    let half = size / 2;
    // 점 하나가 칸 하나를 차지할 때까지 내려간다. 아주 가까운 점들은 24번 나눈 칸에 함께 든다.
    for (let depth = 0; ; depth++) {
      const m = t.mass[cell];
      const [ox, oy] = [t.x[cell], t.y[cell]];
      t.x[cell] = (ox * m + px) / (m + 1);
      t.y[cell] = (oy * m + py) / (m + 1);
      t.mass[cell] = m + 1;
      if (m === 0 || depth >= 24) break;
      if (m === 1) place(t, cell, ox, oy, cx, cy, half);
      const q = (px >= cx + half ? 1 : 0) + (py >= cy + half ? 2 : 0);
      if (q & 1) cx += half;
      if (q & 2) cy += half;
      half /= 2;
      cell = t.kids[cell * 4 + q] || grow(t, cell, q);
    }
  }
  return t;
}

/** 칸에 혼자 있던 점을 자식 칸으로 내린다. */
function place(t: Tree, cell: number, x: number, y: number, cx: number, cy: number, half: number): void {
  const kid = grow(t, cell, (x >= cx + half ? 1 : 0) + (y >= cy + half ? 2 : 0));
  t.mass[kid] = 1;
  t.x[kid] = x;
  t.y[kid] = y;
}

function grow(t: Tree, cell: number, q: number): number {
  const kid = t.mass.length;
  t.kids[cell * 4 + q] = kid;
  t.kids.push(0, 0, 0, 0);
  t.mass.push(0);
  t.x.push(0);
  t.y.push(0);
  return kid;
}

const stack: number[] = [];
const sizes: number[] = [];

function repel(t: Tree, at: Float32Array, v: Float32Array, i: number, strength: number): void {
  const px = at[i * 2];
  const py = at[i * 2 + 1];
  stack.push(0);
  sizes.push(t.size);
  while (stack.length) {
    const cell = stack.pop()!;
    const size = sizes.pop()!;
    const m = t.mass[cell];
    if (!m) continue;
    const dx = px - t.x[cell];
    const dy = py - t.y[cell];
    const d2 = dx * dx + dy * dy;
    const k = cell * 4;
    const leaf = !(t.kids[k] || t.kids[k + 1] || t.kids[k + 2] || t.kids[k + 3]);
    if (leaf || size * size < THETA * THETA * d2) {
      if (d2 === 0 && m === 1) continue; // 자기 자신
      // 같은 자리에 겹친 점은 순번으로 정한 쪽으로 벌린다.
      const [ux, uy] = d2 < 1e-4 ? [Math.cos(i), Math.sin(i)] : [dx, dy];
      const f = (strength * SPACING * m) / Math.max(d2, 30);
      v[i * 2] += ux * f;
      v[i * 2 + 1] += uy * f;
      continue;
    }
    for (let q = 0; q < 4; q++) {
      if (!t.kids[k + q]) continue;
      stack.push(t.kids[k + q]);
      sizes.push(size / 2);
    }
  }
}
