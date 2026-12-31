// diff 탭에 보이는 줄(순수 함수). 백엔드가 준 바뀐 자리(src-tauri/src/compare.rs)로 묶음과 줄의 차례를 셈한다. 줄이 수천만이어도 줄마다
// 객체를 만들지 않고, 물어본 줄만 만든다. 글은 여기 없다(lines.ts).

export type LineKind = 'ctx' | 'add' | 'del' | 'meta';
export type Side = 'old' | 'new';

export interface DiffLine {
  kind: LineKind;
  /** 옛 쪽 줄 번호(1부터). 추가 줄·표시 줄에는 없다. */
  oldNo?: number;
  /** 새 쪽 줄 번호(1부터). 삭제 줄·표시 줄에는 없다. */
  newNo?: number;
  /** `meta` 줄이 붙는 쪽. 양쪽이면 `both`(바뀌지 않은 마지막 줄이 양쪽 다 개행이 없을 때). */
  side?: Side | 'both';
}

export type Row =
  | { kind: 'hunk'; hunk: number; header: string }
  | { kind: 'line'; hunk: number; line: DiffLine }
  /** 나란히 보기의 한 줄. 없는 쪽은 null이다. */
  | { kind: 'pair'; hunk: number; left: DiffLine | null; right: DiffLine | null };

export const NO_EOL = '\\ No newline at end of file';

/** 한쪽 파일의 줄 수와, 글이 있고 마지막 개행이 없는지. */
export interface SideShape {
  lines: number;
  noEol: boolean;
}

/** 바뀐 자리들. 줄 번호는 0부터다. */
export interface Changes {
  count: number;
  oldAt: Uint32Array;
  newAt: Uint32Array;
  dels: Uint32Array;
  adds: Uint32Array;
}

/** `사이 줄 수, 뺀 줄 수, 더한 줄 수`의 되풀이를 푼다. */
export function parseChanges(script: string): Changes {
  let size = 16;
  let numbers = new Uint32Array(size * 3);
  let n = 0;
  for (let i = 0, value = 0, open = false; i <= script.length; i++) {
    const digit = i < script.length ? script.charCodeAt(i) - 48 : -1;
    if (digit >= 0 && digit <= 9) {
      value = value * 10 + digit;
      open = true;
    } else if (open) {
      if (n === numbers.length) {
        size *= 2;
        const grown = new Uint32Array(size * 3);
        grown.set(numbers);
        numbers = grown;
      }
      numbers[n++] = value;
      value = 0;
      open = false;
    }
  }
  const count = n / 3;
  const out: Changes = { count, oldAt: new Uint32Array(count), newAt: new Uint32Array(count), dels: new Uint32Array(count), adds: new Uint32Array(count) };
  for (let c = 0, a = 0, b = 0; c < count; c++) {
    const [gap, del, add] = [numbers[c * 3], numbers[c * 3 + 1], numbers[c * 3 + 2]];
    out.oldAt[c] = a + gap;
    out.newAt[c] = b + gap;
    out.dels[c] = del;
    out.adds[c] = add;
    a += gap + del;
    b += gap + add;
  }
  return out;
}

/** 묶음에 싣는 바뀐 줄 앞뒤의 줄 수. */
const CONTEXT = 3;

/** 같은 모양의 줄이 이어지는 토막. */
const HUNK = 0;
const CTX = 1;
const DEL = 2;
const ADD = 3;
const META = 4;
const PAIR = 5;
const SIDES = ['old', 'new', 'both'] as const;

/** 목록에서 `x` 이하인 마지막 자리. */
function lastAtMost(xs: ArrayLike<number>, x: number, count = xs.length): number {
  let [low, high] = [0, count];
  while (low < high) {
    const mid = (low + high) >> 1;
    if (xs[mid] <= x) low = mid + 1;
    else high = mid;
  }
  return low - 1;
}

export class Rows {
  /** 화면의 줄 수(묶음 머리 포함). */
  count = 0;
  /** 묶음 머리의 자리. */
  readonly hunks: number[] = [];
  // 토막마다: 시작 자리, 종류, 옛 · 새 줄 번호의 시작(1부터), 나란히 보기의 양쪽 줄 수, 묶음 번호.
  private readonly start: number[] = [];
  private readonly kind: number[] = [];
  private readonly a: number[] = [];
  private readonly b: number[] = [];
  private readonly na: number[] = [];
  private readonly nb: number[] = [];
  /** 통합 보기에서 쪽마다 줄 번호가 있는 토막들(번호 차례). */
  private readonly numbered: Record<Side, { from: number[]; segment: number[] }> = { old: { from: [], segment: [] }, new: { from: [], segment: [] } };
  private readonly headers: { from: [number, number]; size: [number, number] }[] = [];

  /** 가장 큰 줄 번호의 자릿수. */
  readonly digits: number;

  constructor(
    private readonly changes: Changes,
    old: SideShape,
    next: SideShape,
    split: boolean,
  ) {
    this.digits = String(Math.max(old.lines, next.lines)).length;
    const { count, oldAt, newAt, dels, adds } = changes;
    for (let c = 0; c < count; ) {
      const lead = Math.min(CONTEXT, oldAt[c], newAt[c]);
      const [fromA, fromB] = [oldAt[c] - lead, newAt[c] - lead];
      this.hunks.push(this.count);
      this.push(HUNK, 0, 0, 1, 0);
      let [a, b] = [fromA, fromB];
      for (;;) {
        this.push(CTX, a + 1, b + 1, oldAt[c] - a, 0);
        const last = c === count - 1;
        // 마지막 개행이 없는 줄이 바뀐 줄이면 그 쪽 줄들 바로 뒤에 표시가 선다.
        const oldMark = last && old.noEol && dels[c] > 0 && oldAt[c] + dels[c] === old.lines;
        const newMark = last && next.noEol && adds[c] > 0 && newAt[c] + adds[c] === next.lines;
        if (split) {
          this.push(PAIR, oldAt[c] + 1, newAt[c] + 1, dels[c], adds[c]);
          if (oldMark) this.push(META, 0, 0, 1, 0);
        } else {
          this.push(DEL, oldAt[c] + 1, 0, dels[c], 0);
          if (oldMark) this.push(META, 0, 0, 1, 0);
          this.push(ADD, 0, newAt[c] + 1, adds[c], 0);
        }
        if (newMark) this.push(META, 1, 0, 1, 0);
        [a, b] = [oldAt[c] + dels[c], newAt[c] + adds[c]];
        c++;
        // 다음 바뀜의 앞 문맥이 이 묶음의 뒤 문맥과 겹치거나 맞닿으면 한 묶음으로 잇는다.
        if (c === count || oldAt[c] - a > 2 * CONTEXT) break;
      }
      const tail = Math.min(CONTEXT, old.lines - a);
      this.push(CTX, a + 1, b + 1, tail, 0);
      // 바뀌지 않은 마지막 줄이 양쪽 다 개행이 없다.
      if (tail > 0 && a + tail === old.lines && old.noEol) this.push(META, 2, 0, 1, 0);
      const size: [number, number] = [a + tail - fromA, b + tail - fromB];
      this.headers.push({ from: [size[0] ? fromA + 1 : fromA, size[1] ? fromB + 1 : fromB], size });
    }
  }

  private push(kind: number, a: number, b: number, na: number, nb: number): void {
    const size = Math.max(na, nb);
    if (size === 0) return;
    const number = (side: Side, from: number) => {
      this.numbered[side].from.push(from);
      this.numbered[side].segment.push(this.start.length);
    };
    if (kind === CTX || kind === DEL) number('old', a);
    if (kind === CTX || kind === ADD) number('new', b);
    this.start.push(this.count);
    this.kind.push(kind);
    this.a.push(a);
    this.b.push(b);
    this.na.push(na);
    this.nb.push(nb);
    this.count += size;
  }

  hunkOf(row: number): number {
    return lastAtMost(this.hunks, row);
  }

  at(row: number): Row {
    const s = lastAtMost(this.start, row);
    const k = row - this.start[s];
    const hunk = this.hunkOf(row);
    const [a, b] = [this.a[s] + k, this.b[s] + k];
    switch (this.kind[s]) {
      case HUNK: {
        const { from, size } = this.headers[hunk];
        return { kind: 'hunk', hunk, header: `@@ -${from[0]},${size[0]} +${from[1]},${size[1]} @@` };
      }
      case PAIR:
        return { kind: 'pair', hunk, left: k < this.na[s] ? { kind: 'del', oldNo: a } : null, right: k < this.nb[s] ? { kind: 'add', newNo: b } : null };
      case DEL:
        return { kind: 'line', hunk, line: { kind: 'del', oldNo: a } };
      case ADD:
        return { kind: 'line', hunk, line: { kind: 'add', newNo: b } };
      case META:
        return { kind: 'line', hunk, line: { kind: 'meta', side: SIDES[this.a[s]] } };
      default:
        return { kind: 'line', hunk, line: { kind: 'ctx', oldNo: a, newNo: b } };
    }
  }

  /** 통합 보기에서 한쪽의 줄 번호가 있는 자리. 묶음에 없으면 null이다. */
  rowOf(side: Side, no: number): number | null {
    const { from, segment } = this.numbered[side];
    const k = lastAtMost(from, no);
    if (k < 0) return null;
    const s = segment[k];
    return no < from[k] + this.na[s] ? this.start[s] + (no - from[k]) : null;
  }

  /** 나란히 보기에서 그 줄이 있는 자리. */
  pairRow(line: DiffLine): number | null {
    let [low, high] = [0, this.start.length];
    // 토막의 줄 번호는 양쪽 다 차례대로 는다. 표시 줄 · 묶음 머리에는 번호가 없어 앞의 것을 본다.
    const before = (s: number) => {
      while (s >= 0 && this.kind[s] !== CTX && this.kind[s] !== PAIR) s--;
      return s < 0 || (line.newNo !== undefined ? this.b[s] <= line.newNo : this.a[s] <= line.oldNo!);
    };
    while (low < high) {
      const mid = (low + high) >> 1;
      if (before(mid)) low = mid + 1;
      else high = mid;
    }
    for (let s = low - 1; s >= 0; s--) {
      const paired = this.kind[s] === PAIR;
      if (!paired && this.kind[s] !== CTX) continue;
      const k = line.newNo !== undefined ? line.newNo - this.b[s] : line.oldNo! - this.a[s];
      const size = paired && line.newNo !== undefined ? this.nb[s] : this.na[s];
      if (k >= 0 && k < size) return this.start[s] + k;
      // 더한 줄이 없는 자리는 다음 토막과 새 쪽 번호가 같다. 한 토막 더 앞까지만 본다.
      if (size > 0) return null;
    }
    return null;
  }

  /** 한쪽의 줄 번호보다 앞이거나 그 줄에서 시작하는 마지막 바뀐 자리. */
  private changeAt(side: Side, no: number): number {
    return lastAtMost(side === 'old' ? this.changes.oldAt : this.changes.newAt, no - 1);
  }

  private edge(side: Side, c: number): number {
    return side === 'old' ? this.changes.oldAt[c] + this.changes.dels[c] : this.changes.newAt[c] + this.changes.adds[c];
  }

  /** 그 줄이 바뀐 줄인가. */
  isChanged(side: Side, no: number): boolean {
    const c = this.changeAt(side, no);
    return c >= 0 && no <= this.edge(side, c);
  }

  /** 옛 쪽의 바뀌지 않은 줄이 새 쪽에서 몇 번째 줄인가. 뺀 줄이면 null이다. */
  mate(oldNo: number): number | null {
    const c = this.changeAt('old', oldNo);
    if (c < 0) return oldNo;
    if (oldNo <= this.edge('old', c)) return null;
    return this.edge('new', c) + (oldNo - this.edge('old', c));
  }
}
