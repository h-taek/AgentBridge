// diff 탭이 보이는 줄의 글. 많지 않으면 답에 함께 온 글이 전부이고, 많으면 보이는 줄을 그때 묻는다(src-tauri/src/compare.rs).
import { createSignal } from 'solid-js';
import type { Side } from './rows';

export type Texts = Record<Side, [from: number, lines: string[]][]>;
/** 한쪽의 `from`(1부터)에서 `count`줄. `whole`이면 긴 줄도 자르지 않는다. */
export type FetchLines = (side: Side, from: number, count: number, whole: boolean) => Promise<string[]>;

/** 한 번에 묻는 줄 수. */
const PAGE = 500;
/** 이보다 많이 쥐면 비우고 다시 묻는다. */
const KEEP = 50_000;

export class Lines {
  private readonly held: Record<Side, Map<number, string>> = { old: new Map(), new: new Map() };
  /** 묻고 있는 쪽(페이지). */
  private readonly asked = new Set<string>();
  private readonly loaded = createSignal(0);

  constructor(
    texts: Texts | null,
    private readonly fetch: FetchLines,
  ) {
    for (const side of ['old', 'new'] as const) for (const [from, lines] of texts?.[side] ?? []) this.put(side, from, lines);
  }

  private put(side: Side, from: number, lines: string[]): void {
    lines.forEach((text, i) => this.held[side].set(from + i, text));
  }

  /** 글. 아직 없으면 묻고, 오면 이것을 읽은 화면이 다시 그려진다. */
  text(side: Side, no: number): string {
    const text = this.held[side].get(no);
    this.loaded[0]();
    if (text === undefined) void this.ask(side, no);
    return text ?? '';
  }

  private async ask(side: Side, no: number): Promise<void> {
    const page = Math.floor((no - 1) / PAGE);
    const key = `${side}${page}`;
    if (this.asked.has(key)) return;
    this.asked.add(key);
    try {
      const lines = await this.fetch(side, page * PAGE + 1, PAGE, false);
      if (this.held[side].size > KEEP) this.held[side].clear();
      this.put(side, page * PAGE + 1, lines);
      this.loaded[1]((n) => n + 1);
    } catch {
      // 다시 읽어 닫힌 비교다. 새 비교의 글이 온다.
    } finally {
      this.asked.delete(key);
    }
  }

  /** 줄들의 글 전체(메모로 보내는 코드, 줄의 표식). */
  async read(side: Side, from: number, count: number, whole: boolean): Promise<string[]> {
    const have = Array.from({ length: Math.min(count, KEEP) }, (_, i) => this.held[side].get(from + i));
    if (have.length === count && have.every((x) => x !== undefined && !(whole && x.endsWith('…')))) return have as string[];
    const out: string[] = [];
    while (out.length < count) {
      const lines = await this.fetch(side, from + out.length, Math.min(count - out.length, 20_000), whole);
      if (lines.length === 0) break;
      for (const l of lines) out.push(l);
    }
    return out;
  }
}
