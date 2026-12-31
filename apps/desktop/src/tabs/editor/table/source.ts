// 표가 보는 문서. 편집기와 같은 Monaco 문서이고, 원문으로 바꿔 보는 동안에도 색인을 이어 간다.
import { createSignal } from 'solid-js';
import { linesChanged } from '../monaco/changes';
import { lastLineOf } from '../monaco/large';
import type { Model } from '../monaco/setup';
import { TableFind } from './find';
import { fieldRaw, jsonRaw, narrow } from './raw';
import { Row } from './row';
import { RowIndex, type Column } from './rows';
import { scan, type Format } from './scan';
import type { Query } from './match';
import { Work } from './work';

type Edit = Parameters<Model['pushEditOperations']>[1][number];

/** 표의 열. */
export interface Col {
  key: string;
  name: string;
  numeric: boolean;
  /** 글만 있는 열이다(없던 값을 넣을 때 글로 넣는다). */
  textOnly: boolean;
  width: number;
}

/** 문서가 바뀐 일. */
export interface Change {
  /** 줄 `line`(바뀌기 전)이 지금 있는 줄. */
  moved(line: number): number;
  /** 표가 고친 것이 아니다(원문 편집 · 되돌리기 · 바깥 변경). */
  foreign: boolean;
  /** 되돌리기 · 다시 하기로 바뀐 자리. */
  undone: { line: number; column: number } | null;
}

export class Source {
  readonly index: RowIndex;
  readonly find: TableFind;
  /** 열과, 끌어서 바꾼 폭(열의 `key`마다). 원문이나 비교 화면에 다녀와도 남는다. */
  readonly cols = createSignal<Col[]>([]);
  readonly widths = createSignal<ReadonlyMap<string, number>>(new Map());
  /** 문서나 색인이 바뀔 때마다 는다. */
  readonly version: () => number;
  private readonly bump: () => void;
  private readonly rows = new Map<number, Row>();
  /** 훑는 일꾼 하나와, 찾는 일꾼들. */
  private readonly scanner = new Work(1);
  private readonly searchers = new Work(3);
  private writing = false;
  private quotes = true;
  private readonly off: { dispose(): void };
  onChange: ((c: Change) => void) | null = null;
  onIndex: (() => void) | null = null;

  constructor(
    readonly model: Model,
    readonly format: Format,
  ) {
    const [version, setVersion] = createSignal(0);
    this.version = version;
    this.bump = () => setVersion((n) => n + 1);
    const lines = {
      count: () => model.getLineCount(),
      text: (from: number, to: number) => this.text(from, to),
      reach: (from: number, to: number, size: number) => Math.min(to, lastLineOf(model, from, size)),
    };
    this.find = new TableFind(
      () =>
        this.index.chunks().map(({ sum, from, to }) => {
          // CSV의 열 이름은 셀이 아니다.
          const first = Math.max(from, this.head);
          return { sum, from: first < to ? this.index.lineOf(first) : 1, to: first < to ? this.index.endOf(to - 1) : 0 };
        }),
      (from, to, query) => this.searchers.do<'find'>({ kind: 'find', format, text: this.text(from, to), query, broken: this.index.brokenFrom(from) }),
      () => this.bump(),
    );
    this.index = new RowIndex(
      format,
      lines,
      (text, options) => this.scanner.do<'scan'>({ kind: 'scan', format, text, options }),
      (text, options) => scan(format, text, options),
      () => {
        this.onIndex?.();
        this.find.refresh();
      },
    );
    this.index.reset();
    this.off = model.onDidChangeContent((e) => {
      if (e.isFlush) {
        this.rows.clear();
        this.onChange?.({ moved: (line) => Math.min(line, model.getLineCount()), foreign: true, undone: null });
        this.index.reset();
        return;
      }
      const changes = linesChanged(e);
      if (changes.some((c) => c.added !== c.end - c.start)) this.rows.clear();
      else for (const c of changes) for (let line = c.start; line <= c.end; line++) this.rows.delete(line);
      // 여러 줄에 걸친 행은 시작하는 줄로 기억한다. 그런 행이 있으면 모두 다시 읽는다.
      if (format === 'csv') this.rows.clear();
      const last = changes[changes.length - 1];
      this.onChange?.({
        moved: (line) => {
          for (const c of changes) if (line > c.end) line += c.added - (c.end - c.start);
            else if (line > c.start + c.added) line = c.start + c.added;
          return line;
        },
        foreign: !this.writing,
        undone: (e.isUndoing || e.isRedoing) && last ? { line: last.start, column: last.column } : null,
      });
      this.index.edit(changes, !this.writing || this.quotes);
    });
  }

  dispose(): void {
    this.off.dispose();
    this.index.dispose();
    this.find.setQuery(null);
    this.scanner.dispose();
    this.searchers.dispose();
  }

  /** 열 이름으로 쓰는 앞쪽 행의 수. */
  get head(): number {
    return this.format === 'jsonl' ? 0 : 1;
  }

  /** 표에 보이는 행의 수. */
  get count(): number {
    return Math.max(0, this.index.rows - this.head);
  }

  text(from: number, to: number): string {
    const { model } = this;
    if (from === to) return model.getLineContent(from);
    return model.getValueInRange({ startLineNumber: from, startColumn: 1, endLineNumber: to, endColumn: model.getLineMaxColumn(to) });
  }

  /** 표의 `i`번째 행(열 이름은 빼고 0부터, -1이면 열 이름). */
  row(i: number): Row {
    const line = this.index.lineOf(i + this.head);
    let row = this.rows.get(line);
    if (!row) {
      if (this.rows.size > 1000) this.rows.clear();
      row = new Row(this.format, line, this.text(line, this.index.endOf(i + this.head)), this.index.brokenFrom(line)?.from === 0);
      this.rows.set(line, row);
    }
    return row;
  }

  /** `line`이 든 행. */
  rowAt(line: number): number {
    return Math.min(Math.max(0, this.index.rowAt(Math.min(line, this.model.getLineCount())) - this.head), Math.max(0, this.count - 1));
  }

  columns(): { columns: Column[]; bad: number } {
    return this.index.columns();
  }

  /** 행의 글 안의 자리 → 문서의 자리. */
  offset(row: Row, at: number): number {
    return this.model.getOffsetAt({ lineNumber: row.line, column: 1 }) + at;
  }

  /** 문서의 자리 `at`에 있는 원문 `old`를 `next`로 바꾼다. 바뀐 글자만 고친다. */
  write(at: number, old: string, next: string): void {
    const { from, to, text } = narrow(old, next);
    if (from === to && !text) return;
    this.apply([this.edit(at + from, at + to, text)], old.slice(from, to).includes('"') || text.includes('"'));
  }

  private edit(from: number, to: number, text: string): Edit {
    const [a, b] = [this.model.getPositionAt(from), this.model.getPositionAt(to)];
    return { range: { startLineNumber: a.lineNumber, startColumn: a.column, endLineNumber: b.lineNumber, endColumn: b.column } as Edit['range'], text };
  }

  private apply(edits: Edit[], quotes = true): void {
    this.writing = true;
    this.quotes = quotes;
    try {
      this.model.pushEditOperations([], edits, () => null);
    } finally {
      this.writing = false;
    }
  }

  /** 찾은 것을 모두 바꾼다. 되돌리기 한 번으로 돌아온다. */
  async replaceAll(query: Query, replace: string): Promise<void> {
    const { model, format } = this;
    const version = model.getVersionId();
    const edits: Edit[] = [];
    // 덩이의 경계가 정해져야 나눌 수 있다.
    while (!this.index.complete) await new Promise((r) => setTimeout(r, 50));
    const chunks = this.index.chunks();
    const one = async ({ from, to }: (typeof chunks)[number]) => {
      const first = Math.max(from, this.head);
      if (first >= to || model.isDisposed() || model.getVersionId() !== version) return;
      const [a, b] = [this.index.lineOf(first), this.index.endOf(to - 1)];
      const text = this.text(a, b);
      const found = await this.searchers.do<'replace'>({ kind: 'replace', format, text, query, replace, broken: this.index.brokenFrom(a) });
      if (found.length === 0 || model.isDisposed() || model.getVersionId() !== version) return;
      // 덩이마다 처음 바꿀 자리부터 마지막 자리까지를 글 하나로 넣는다. 셀마다 넣으면 수백만 번 고치게 된다.
      const [start, end] = [found[0].from, found[found.length - 1].to];
      const out: string[] = [];
      let at = start;
      for (const { from: f, to: t, raw } of found) {
        out.push(text.slice(at, f), raw);
        at = t;
      }
      const base = model.getOffsetAt({ lineNumber: a, column: 1 });
      edits.push(this.edit(base + start, base + end, out.join('')));
    };
    // 글을 한꺼번에 다 보내면 파일이 메모리에 여러 벌이 된다.
    let next = 0;
    const hand = async () => {
      while (next < chunks.length) await one(chunks[next++]);
    };
    await Promise.all([hand(), hand(), hand(), hand()]);
    // 그사이 문서가 바뀌었으면 자리가 맞지 않는다.
    if (edits.length === 0 || model.isDisposed() || model.getVersionId() !== version) return;
    model.pushStackElement();
    this.apply(edits);
    model.pushStackElement();
  }
}

/** 셀의 원문. */
export const rawOf = (format: Format, old: string, kind: number, value: string): string | null =>
  format === 'jsonl' ? jsonRaw(old, kind, value) : fieldRaw(old, value, format);
