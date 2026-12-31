// 표의 행과 문서의 줄을 잇는 색인. 문서를 덩이로 나눠 뒤에서 훑고(scan.ts), 고친 덩이만 다시 훑는다.
// - 아직 훑지 않은 곳은 한 줄을 한 행으로 친다. 그래서 큰 파일도 바로 끝까지 갈 수 있고, 칸 안에 줄바꿈이 있으면 훑은 뒤에 맞춘다.
// - 닫히지 않은 따옴표가 있으면 거기까지를 읽을 수 없는 행으로 두고 다음 줄부터 다시 읽는다. 그러지 않으면 파일 끝까지가 한 칸이 된다.
import type { Broken, Format, ScanOptions, Sum } from './scan';

/** 문서의 줄(1부터). */
export interface Lines {
  count(): number;
  text(from: number, to: number): string;
  /** `from`에서 `size`글자를 넘기는 줄. `to`를 넘지 않는다. */
  reach(from: number, to: number, size: number): number;
}

export interface Column {
  /** JSONL은 이름, CSV는 빈 글자(자리로 가린다). */
  key: string;
  seen: number;
  numbers: number;
  strings: number;
  /** 값의 폭(처음 나온 덩이에서 잰 것). */
  units: number;
}

/** 앞에서 `upto`개 덩이까지 모은 열. */
interface Merged {
  upto: number;
  ids: Map<string, number>;
  columns: Column[];
  bad: number;
}

interface Part {
  lines: number;
  /** 훑은 결과. `stale`이면 고치기 전의 것이다. */
  sum: Sum | null;
  stale: boolean;
}

/** 일꾼에 한 번에 보내는 글자 수. */
const BATCH = 4 << 20;
/** 이만큼까지는 고친 그 자리에서 바로 훑는다. */
const NOW = 4 << 20;
/** 큰 문서도 이만큼은 먼저 훑어, 첫 화면부터 열이 보이게 한다. */
const FIRST = 1 << 18;
/** 훑는 동안 화면에 알리는 간격. */
const EVERY_MS = 100;

/** `ends[i]`가 `at`보다 큰 첫 자리. */
function after(ends: Float64Array, at: number): number {
  let [low, high] = [0, ends.length - 1];
  while (low < high) {
    const mid = (low + high) >> 1;
    if (ends[mid] > at) high = mid;
    else low = mid + 1;
  }
  return low;
}

export class RowIndex {
  private parts: Part[] = [];
  /** 덩이마다 그 끝까지의 줄 수 · 행 수. */
  private lineEnds = new Float64Array(0);
  private rowEnds = new Float64Array(0);
  /** 닫히지 않은 따옴표가 있는 행의 줄들(1부터). */
  private broken: Broken | null = null;
  private merged: Merged | null = null;
  private generation = 0;
  private running = false;
  private disposed = false;

  constructor(
    private readonly format: Format,
    private readonly lines: Lines,
    /** 뒤에서 훑는다(일꾼). */
    private readonly later: (text: string, options: ScanOptions) => Promise<Sum[]>,
    /** 그 자리에서 훑는다. */
    private readonly now: (text: string, options: ScanOptions) => Sum[],
    private readonly changed: () => void,
  ) {}

  /** 처음부터 훑는다. */
  reset(): void {
    this.generation++;
    this.broken = null;
    this.merged = null;
    this.parts = [{ lines: this.lines.count(), sum: null, stale: true }];
    this.count();
    this.scanNow();
    if (this.parts[0].stale) {
      const job = this.next(FIRST)!;
      this.put(job.i, this.now(job.text, job.options));
    }
    void this.run();
  }

  dispose(): void {
    this.disposed = true;
    this.generation++;
  }

  // ─── 묻기 ───

  /** 닫히지 않은 따옴표가 있는 행의 줄들. `first`번째 줄을 0으로 센다. */
  brokenFrom(first: number): Broken | null {
    return this.broken && { from: this.broken.from - first, to: this.broken.to - first };
  }

  /** 다 훑었다. */
  get complete(): boolean {
    return !this.parts.some((p) => p.stale);
  }

  /** 행의 수(CSV는 첫 행인 열 이름도 센다). 파일 끝의 빈 줄은 행이 아니다. */
  get rows(): number {
    const all = this.rowEnds[this.rowEnds.length - 1] ?? 0;
    const last = this.lines.count();
    return this.lines.text(last, last) === '' && this.rowAt(last) === all - 1 && this.lineOf(all - 1) === last ? all - 1 : all;
  }

  /** `row`번째(0부터) 행이 시작하는 줄. */
  lineOf(row: number): number {
    const i = after(this.rowEnds, row);
    const [line, first] = i ? [this.lineEnds[i - 1], this.rowEnds[i - 1]] : [0, 0];
    const starts = this.startsOf(i);
    return line + 1 + (starts ? starts[row - first] : row - first);
  }

  /** `row`번째 행이 끝나는 줄. */
  endOf(row: number): number {
    return row + 1 < (this.rowEnds[this.rowEnds.length - 1] ?? 0) ? this.lineOf(row + 1) - 1 : this.lines.count();
  }

  /** `line`이 든 행. */
  rowAt(line: number): number {
    const i = after(this.lineEnds, line - 1);
    const [before, first] = i ? [this.lineEnds[i - 1], this.rowEnds[i - 1]] : [0, 0];
    const starts = this.startsOf(i);
    const at = line - 1 - before;
    if (!starts) return first + at;
    let [low, high] = [0, starts.length];
    while (low < high) {
      const mid = (low + high) >> 1;
      if (starts[mid] <= at) low = mid + 1;
      else high = mid;
    }
    // 앞 덩이에서 시작한 행이면 앞 덩이의 마지막 행이다.
    return Math.max(0, first + low - 1);
  }

  /** 열과 읽을 수 없는 줄의 수. 훑은 곳까지다. */
  columns(): Merged {
    const m: Merged = this.merged ?? { upto: 0, ids: new Map(), columns: [], bad: 0 };
    // 뒤에서 덩이가 더 오면 이어서 센다. 가운데가 비었으면(크게 고친 뒤) 다음에 처음부터 다시 센다.
    let known = this.parts.length;
    while (known > 0 && !this.parts[known - 1].sum) known--;
    this.merged = this.parts.slice(m.upto, known).every((p) => p.sum) ? m : null;
    for (; m.upto < known; m.upto++) {
      const sum = this.parts[m.upto].sum;
      if (!sum) continue;
      m.bad += sum.bad;
      sum.keys.forEach((key, i) => {
        const id = this.format === 'jsonl' ? (m.ids.get(key) ?? -1) : i < m.columns.length ? i : -1;
        const c = id < 0 ? { key, seen: 0, numbers: 0, strings: 0, units: sum.units[i] } : m.columns[id];
        if (id < 0) m.ids.set(key, m.columns.push(c) - 1);
        c.seen += sum.seen[i];
        c.numbers += sum.numbers[i];
        c.strings += sum.strings[i];
      });
    }
    return m;
  }

  /** 훑은 덩이와 거기서 시작하는 행들(끝은 뺀다). 찾기(find.ts)가 덩이마다 결과를 둔다. 아직 훑지 않은 덩이는 null이다. */
  chunks(): { sum: Sum | null; from: number; to: number }[] {
    return this.parts.map(({ sum, stale }, i) => ({ sum: stale ? null : sum, from: i ? this.rowEnds[i - 1] : 0, to: this.rowEnds[i] }));
  }

  // ─── 고침 ───

  /**
   * 문서의 `start`~`end`줄이 줄바꿈이 `added`개인 글로 바뀌었다. `quotes`는 따옴표가 바뀌었을 수 있는가 — 아니면 닫히지 않은 따옴표를 다시
   * 찾지 않는다. 바뀐 곳은 뒤에서부터 준다(자리가 모두 바뀌기 전의 것이다).
   */
  edit(changes: { start: number; end: number; added: number }[], quotes = true): void {
    this.generation++;
    for (const { start, end, added } of changes) {
      const [i, j] = [after(this.lineEnds, start - 1), after(this.lineEnds, end - 1)];
      const delta = added - (end - start);
      const lines = this.parts.slice(i, j + 1).reduce((n, p) => n + p.lines, 0) + delta;
      this.parts.splice(i, j - i + 1, { lines, sum: i === j ? this.parts[i].sum : null, stale: true });
      if (this.merged && i < this.merged.upto) this.merged = null;
      this.count();
      if (!this.broken) continue;
      const { from, to } = this.broken;
      const inside = to >= start && from <= end;
      if (from > end) this.broken = { from: from + delta, to: to + delta };
      if (!inside && !quotes) continue;
      this.parts[after(this.lineEnds, this.broken.from - 1)].stale = true;
      this.broken = null;
    }
    this.scanNow();
    void this.run();
  }

  // ─── 훑기 ───

  /** 줄이 바뀌어 낡은 `starts`는 쓰지 않는다. */
  private startsOf(i: number): Uint32Array | null {
    const p = this.parts[i];
    return p?.sum && p.sum.lines === p.lines ? p.sum.starts : null;
  }

  private count(): void {
    const n = this.parts.length;
    this.lineEnds = new Float64Array(n);
    this.rowEnds = new Float64Array(n);
    let [lines, rows] = [0, 0];
    this.parts.forEach((p, i) => {
      lines += p.lines;
      rows += p.sum && p.sum.lines === p.lines ? p.sum.rows : p.lines;
      this.lineEnds[i] = lines;
      this.rowEnds[i] = rows;
    });
  }

  /** 다음에 훑을 글. 없으면 null이다. */
  private next(size: number): { i: number; text: string; options: ScanOptions } | null {
    let i = this.parts.findIndex((p) => p.stale);
    if (i < 0) {
      if (!this.breakOpenQuote()) return null;
      i = this.parts.findIndex((p) => p.stale);
    }
    const first = (i ? this.lineEnds[i - 1] : 0) + 1;
    const end = this.lineEnds[i];
    const { broken } = this;
    let to = this.lines.reach(first, end, size);
    // 읽을 수 없는 행은 한 번에 건넨다.
    if (broken && broken.from >= first && broken.from <= to) to = Math.max(to, broken.to);
    const options = {
      open: i > 0 && (this.parts[i - 1].sum?.openOut ?? false),
      broken: this.brokenFrom(first),
      last: to === this.lines.count(),
      head: first === 1,
    };
    return { i, text: this.lines.text(first, to), options };
  }

  private put(i: number, sums: Sum[]): void {
    const rest = this.parts[i].lines - sums.reduce((n, s) => n + s.lines, 0);
    const made: Part[] = sums.map((sum) => ({ lines: sum.lines, sum, stale: false }));
    if (rest > 0) made.push({ lines: rest, sum: null, stale: true });
    if (this.merged && i < this.merged.upto) this.merged = null;
    this.parts.splice(i, 1, ...made);
    // 따옴표 안에서 끝났는지가 달라졌으면 뒤 덩이의 행도 달라진다.
    const after = this.parts[i + made.length];
    const open = made[made.length - 1].sum?.openOut;
    if (after?.sum && open !== undefined && after.sum.openIn !== open) after.stale = true;
    this.count();
  }

  /** 끝까지 닫히지 않은 따옴표가 있으면 그 줄을 정하고 다시 훑게 한다. */
  private breakOpenQuote(): boolean {
    const last = this.parts.length - 1;
    if (!this.parts[last]?.sum?.openOut) return false;
    const find = (at: 'openLine' | 'openAt') => {
      let i = last;
      while (i > 0 && this.parts[i].sum![at] < 0) i--;
      return { i, line: (i ? this.lineEnds[i - 1] : 0) + 1 + Math.max(0, this.parts[i].sum![at]) };
    };
    const { i, line } = find('openLine');
    this.broken = { from: line, to: find('openAt').line };
    this.parts[i].stale = true;
    return true;
  }

  /** 짧으면 바로 훑는다. 고친 셀이 낡은 색인으로 그려지는 순간을 두지 않는다. */
  private scanNow(): void {
    for (let left = NOW; left > 0; ) {
      const i = this.parts.findIndex((p) => p.stale);
      if (i < 0 && !this.parts[this.parts.length - 1]?.sum?.openOut) break;
      if (i >= 0) {
        const [first, end] = [(i ? this.lineEnds[i - 1] : 0) + 1, this.lineEnds[i]];
        if (this.lines.reach(first, end, left) < end) break;
      }
      const job = this.next(left);
      if (!job) break;
      if (job.text.length > left) break;
      left -= job.text.length + 1;
      const sums = this.now(job.text, job.options);
      if (sums.length === 0) break;
      this.put(job.i, sums);
    }
  }

  private async run(): Promise<void> {
    this.changed();
    if (this.running) return;
    this.running = true;
    let told = performance.now();
    try {
      for (;;) {
        const job = this.disposed ? null : this.next(BATCH);
        if (!job) break;
        const generation = this.generation;
        const sums = await this.later(job.text, job.options);
        // 그사이 고쳤으면 이 결과는 버리고 다시 고른다.
        if (this.disposed) return;
        if (generation !== this.generation) continue;
        this.put(job.i, sums);
        if (performance.now() - told > EVERY_MS) {
          told = performance.now();
          this.changed();
        }
      }
    } finally {
      this.running = false;
    }
    if (!this.disposed) this.changed();
  }
}
