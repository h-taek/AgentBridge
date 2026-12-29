// 고른 줄을 다시 찾는 색인(순수 함수). 다시 읽을 때 한 번 만들어 재사용한다.
// 표식은 줄의 종류·글과, 고른 쪽 파일에서 바로 앞 두 줄·바로 뒤 두 줄의 글이다. 같은 글이 여럿이어도
// 이웃까지 맞는 줄이 파일 전체에서 정확히 하나일 때만 그 줄로 본다.
import type { DiffLine, LineKind } from './diff';

export interface Mark {
  kind: LineKind;
  text: string;
  before: string[];
  after: string[];
}

type Side = 'old' | 'new';

export interface LineIndex {
  /** 전체 줄 목록(diff 결과). */
  ops: DiffLine[];
  /** 전체 줄 목록 안 자리. */
  opAt: Map<DiffLine, number>;
  /** 쪽별 파일 순서 줄(번호가 있는 줄만). */
  seq: Record<Side, DiffLine[]>;
  /** 쪽별 줄 → 그 쪽 파일 순서 자리. */
  pos: Record<Side, Map<DiffLine, number>>;
  /** 쪽별 (종류+글) → 같은 글의 줄들. */
  byKey: Record<Side, Map<string, DiffLine[]>>;
}

const keyOf = (kind: LineKind, text: string) => `${kind}\u0001${text}`;

export function buildIndex(ops: DiffLine[]): LineIndex {
  const idx: LineIndex = {
    ops,
    opAt: new Map(),
    seq: { old: [], new: [] },
    pos: { old: new Map(), new: new Map() },
    byKey: { old: new Map(), new: new Map() },
  };
  ops.forEach((l, k) => {
    idx.opAt.set(l, k);
    const key = keyOf(l.kind, l.text);
    for (const side of ['old', 'new'] as const) {
      if (side === 'old' ? l.oldNo === undefined : l.newNo === undefined) continue;
      idx.pos[side].set(l, idx.seq[side].length);
      idx.seq[side].push(l);
      const list = idx.byKey[side].get(key);
      if (list) list.push(l);
      else idx.byKey[side].set(key, [l]);
    }
  });
  return idx;
}

/** 줄의 표식. `line`은 색인의 줄이고 그 쪽 번호가 있어야 한다. */
export function markAt(idx: LineIndex, line: DiffLine, side: Side): Mark {
  const seq = idx.seq[side];
  const at = idx.pos[side].get(line) ?? 0;
  return {
    kind: line.kind,
    text: line.text,
    before: seq.slice(Math.max(0, at - 2), at).map((l) => l.text),
    after: seq.slice(at + 1, at + 3).map((l) => l.text),
  };
}

/** 현재 줄의 이웃이 표식의 이웃을 포함하는지. 앞은 끝에, 뒤는 처음에 맞춘다(파일 끝 쪽은 표식이 짧을 수 있다). */
export function neighborsMatch(cur: Mark, m: Mark): boolean {
  const beforeOk =
    cur.before.length >= m.before.length && m.before.every((t, i) => cur.before[cur.before.length - m.before.length + i] === t);
  const afterOk = cur.after.length >= m.after.length && m.after.every((t, i) => cur.after[i] === t);
  return beforeOk && afterOk;
}

/** 표식과 맞는 줄이 파일 전체에서 정확히 하나면 그 줄, 없거나 여럿이면 null. */
export function locateUnique(idx: LineIndex, m: Mark, side: Side): DiffLine | null {
  const candidates = idx.byKey[side].get(keyOf(m.kind, m.text)) ?? [];
  let hit: DiffLine | null = null;
  for (const l of candidates) {
    if (!neighborsMatch(markAt(idx, l, side), m)) continue;
    if (hit) return null;
    hit = l;
  }
  return hit;
}
