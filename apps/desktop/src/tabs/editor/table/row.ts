// 화면에 그리거나 고칠 행 하나. 원문을 들고 있다가 필요한 셀만 푼다.
import { Fields, fieldText, isNumeric, Items, LIST, NUMBER, OBJECT, readFields, readLine, STRING, unquote, type Kind } from './cells';
import { brief, delimOf, type Format } from './scan';

/** 셀의 색(table.css): 수 · 참거짓과 null · 줄인 묶음. 글은 색이 없다. */
export type Tone = '' | 'n' | 'b' | 'o';

export interface Shown {
  text: string;
  tone: Tone;
}

/** 셀은 한 줄로 보인다. */
const flat = (text: string) => text.replace(/\s/g, ' ');

export class Row {
  /** 읽을 수 없는 줄이다. */
  readonly bad: boolean;
  /** JSONL의 줄이 이름을 담는 객체인가 등 줄 전체의 종류. 빈 줄이면 -1이다. */
  readonly kind: Kind;
  private readonly items = new Items();
  private readonly fields = new Fields();
  private readonly slots = new Map<string, number>();

  constructor(
    readonly format: Format,
    /** 행이 시작하는 줄(1부터). */
    readonly line: number,
    readonly text: string,
    broken: boolean,
  ) {
    if (format === 'jsonl') {
      this.kind = readLine(text, 0, this.items);
      this.bad = this.kind === 0;
      for (let i = 0; i < this.items.count && !this.bad; i++) {
        const from = this.items.nameFrom[i];
        this.slots.set(from >= 0 ? unquote(text, from, this.items.nameTo[i]) : this.kind === LIST ? String(i) : '', i);
      }
      return;
    }
    this.kind = LIST;
    this.bad = broken || readFields(text, 0, delimOf(format).charCodeAt(0), format === 'csv', this.fields) < 0;
  }

  /** CSV 행의 칸 수. */
  get count(): number {
    return this.fields.count;
  }

  /** 열의 자리. `key`는 JSONL의 이름, `col`은 CSV의 자리다. 값이 없으면 -1이다. */
  slot(key: string, col: number): number {
    if (this.bad) return -1;
    if (this.format === 'jsonl') return this.slots.get(key) ?? -1;
    return col < this.fields.count ? col : -1;
  }

  range(slot: number): { from: number; to: number } {
    const at = this.format === 'jsonl' ? this.items : this.fields;
    return { from: at.from[slot], to: at.to[slot] };
  }

  kindOf(slot: number): Kind {
    return this.format === 'jsonl' ? this.items.kind[slot] : STRING;
  }

  isNested(slot: number): boolean {
    return slot >= 0 && this.kindOf(slot) >= OBJECT;
  }

  /** 글 안의 자리가 든 셀. 없으면 -1이다. */
  at(offset: number): number {
    const { count, from, to } = this.format === 'jsonl' ? this.items : this.fields;
    for (let i = 0; i < count; i++) if (offset >= from[i] && offset <= to[i]) return i;
    return -1;
  }

  nameAt(slot: number): string {
    for (const [name, i] of this.slots) if (i === slot) return name;
    return '';
  }

  /** 보일 글. 앞에서 `most`글자까지만 푼다. */
  show(slot: number, most: number): Shown {
    if (slot < 0) return { text: '', tone: '' };
    const { from, to } = this.range(slot);
    if (this.format !== 'jsonl') {
      return { text: flat(fieldText(this.text, from, to, this.fields.close[slot], most)), tone: isNumeric(this.text, from, to) ? 'n' : '' };
    }
    const kind = this.items.kind[slot];
    if (kind === STRING) return { text: flat(unquote(this.text, from, to, most)), tone: '' };
    if (kind === OBJECT || kind === LIST) return { text: flat(brief(this.text, from, kind)), tone: 'o' };
    return { text: this.text.slice(from, to), tone: kind === NUMBER ? 'n' : 'b' };
  }

  /** 고칠 글. 묶음은 원문이다. */
  value(slot: number): string {
    const { from, to } = this.range(slot);
    if (this.format !== 'jsonl') return fieldText(this.text, from, to, this.fields.close[slot]);
    return this.items.kind[slot] === STRING ? unquote(this.text, from, to) : this.text.slice(from, to);
  }
}
