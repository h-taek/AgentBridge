// 표에서 찾은 자리들. 덩이마다 따로 찾아 두고(일꾼), 고친 덩이만 다시 찾는다. 몇 번째인지는 앞 덩이의 수를 더해 안다.
import type { Hits, Query } from './match';
import type { Sum } from './scan';

export interface Hit {
  /** 행이 시작하는 줄(1부터). */
  line: number;
  /** 열: CSV는 자리, JSONL은 이름. 읽을 수 없는 줄이면 -1이다. */
  col: number | string;
  /** 그 셀에서 몇 번째인가(0부터). */
  nth: number;
}

export interface Chunk {
  sum: Sum | null;
  /** 이 덩이에서 시작하는 행이 놓인 줄들(1부터, 끝 포함). 행이 없으면 `to`가 `from`보다 작다. */
  from: number;
  to: number;
}

/** 한꺼번에 맡기는 덩이의 수. */
const AT_ONCE = 4;

export class TableFind {
  private query: Query | null = null;
  private found = new WeakMap<Sum, Hits>();
  private asked = new Set<Sum>();
  /** 먼저 찾을 덩이. */
  private wanted: Sum | null = null;
  private waiting: (() => void)[] = [];
  /** 늦게 온 답을 버린다: 찾는 글이 바뀌었거나, 옮겨 가는 중에 또 옮긴다. */
  private queries = 0;
  private steps = 0;
  /** 지금 자리. 그 덩이를 고치면 없어진다. */
  private current: { sum: Sum; i: number } | null = null;
  private list: Chunk[] = [];
  /** 찾기 창이 듣는다. */
  onChange: (() => void) | null = null;

  constructor(
    private readonly chunks: () => Chunk[],
    private readonly search: (from: number, to: number, query: Query) => Promise<Hits>,
    private readonly told: () => void,
  ) {}

  private changed(): void {
    this.told();
    this.onChange?.();
  }

  setQuery(query: Query | null): void {
    this.query = query?.search ? query : null;
    this.found = new WeakMap();
    this.asked.clear();
    this.current = null;
    this.queries++;
    this.steps++;
    this.refresh();
  }

  /** 문서나 색인이 바뀌었다. */
  refresh(): void {
    this.list = this.chunks();
    this.pump();
    this.wake();
    this.changed();
  }

  private pump(): void {
    const { query, queries } = this;
    if (!query) return;
    while (this.asked.size < AT_ONCE) {
      const todo = (c: Chunk) => c.sum && c.to >= c.from && !this.found.has(c.sum) && !this.asked.has(c.sum);
      const next = this.list.find((c) => c.sum === this.wanted && todo(c)) ?? this.list.find(todo);
      if (!next) return;
      const sum = next.sum!;
      this.asked.add(sum);
      void this.search(next.from, next.to, query).then((hits) => {
        if (queries !== this.queries) return;
        this.asked.delete(sum);
        this.found.set(sum, hits);
        this.pump();
        this.wake();
        this.changed();
      });
    }
  }

  private wake(): void {
    for (const w of this.waiting.splice(0)) w();
  }

  /** 찾은 수와, 지금 자리가 몇 번째인가(1부터, 모르면 0). */
  count(): { total: number; at: number } {
    let [total, at] = [0, 0];
    let all = true;
    for (const c of this.list) {
      const hits = c.sum && this.found.get(c.sum);
      if (c.to < c.from) continue;
      if (this.current && c.sum === this.current.sum && all) at = total + this.current.i + 1;
      if (hits) total += hits.lines.length;
      else all = false;
    }
    return { total, at };
  }

  private chunkAt(line: number): number {
    let [low, high] = [0, this.list.length - 1];
    while (low < high) {
      const mid = (low + high + 1) >> 1;
      if (this.list[mid].from <= line) low = mid;
      else high = mid - 1;
    }
    return low;
  }

  /** `hits`에서 덩이의 `line`번째 줄이 시작하는 자리. */
  private static start(hits: Hits, line: number): number {
    let [low, high] = [0, hits.lines.length];
    while (low < high) {
      const mid = (low + high) >> 1;
      if (hits.lines[mid] < line) low = mid + 1;
      else high = mid;
    }
    return low;
  }

  private hit(chunk: Chunk, hits: Hits, i: number): Hit {
    let nth = 0;
    while (i - nth > 0 && hits.lines[i - nth - 1] === hits.lines[i] && hits.cols[i - nth - 1] === hits.cols[i]) nth++;
    return { line: chunk.from + hits.lines[i], col: this.colOf(hits, i), nth };
  }

  private colOf(hits: Hits, i: number): number | string {
    const col = hits.cols[i];
    return col >= 0 && hits.keys.length ? hits.keys[col] : col;
  }

  /** `line`에서 시작하는 행에서 결과가 있는 열들. */
  in(line: number): Set<number | string> {
    const chunk = this.list[this.chunkAt(line)];
    const hits = chunk?.sum && this.found.get(chunk.sum);
    const out = new Set<number | string>();
    if (!hits) return out;
    const at = line - chunk.from;
    for (let i = TableFind.start(hits, at); i < hits.lines.length && hits.lines[i] === at; i++) out.add(this.colOf(hits, i));
    return out;
  }

  now(): Hit | null {
    const chunk = this.current && this.list.find((c) => c.sum === this.current!.sum);
    return chunk ? this.hit(chunk, this.found.get(chunk.sum!)!, this.current!.i) : null;
  }

  /** 지금 자리를 버린다(사용자가 다른 셀을 골랐다). */
  leave(): void {
    this.current = null;
  }

  /**
   * 다음(`dir` 1) · 이전(-1) 결과로 간다. 지금 자리가 없으면 `line`의 행부터 보고, 그 행에서는 `passed`인 결과를 건너뛴다. 끝까지 없으면
   * 반대쪽 끝에서 잇는다.
   */
  async step(dir: 1 | -1, line: number, passed: (hit: Hit) => boolean): Promise<Hit | null> {
    if (!this.query || this.list.length === 0) return null;
    const step = ++this.steps;
    let c = this.current ? this.list.findIndex((x) => x.sum === this.current!.sum) : -1;
    let from: number | null = c >= 0 ? this.current!.i + dir : null;
    if (c < 0) c = this.chunkAt(line);
    for (let tried = 0; tried <= this.list.length; ) {
      const chunk = this.list[c];
      if (!chunk) return null;
      const hits = chunk.sum && this.found.get(chunk.sum);
      if (!hits && chunk.to >= chunk.from) {
        // 아직 찾지 않은 덩이면 기다린다.
        this.wanted = chunk.sum;
        this.pump();
        await new Promise<void>((r) => this.waiting.push(r));
        if (step !== this.steps) return null;
        c = Math.min(c, this.list.length - 1);
        continue;
      }
      if (hits) {
        const n = hits.lines.length;
        let i = from ?? (dir > 0 ? 0 : n - 1);
        if (from === null && tried === 0) {
          const start = TableFind.start(hits, line - chunk.from);
          const end = TableFind.start(hits, line - chunk.from + 1);
          i = dir > 0 ? start : end - 1;
          while (i >= start && i < end && passed(this.hit(chunk, hits, i))) i += dir;
        }
        if (i >= 0 && i < n) {
          this.current = { sum: chunk.sum!, i };
          this.changed();
          return this.hit(chunk, hits, i);
        }
      }
      from = null;
      tried++;
      c = (c + dir + this.list.length) % this.list.length;
    }
    return null;
  }
}
