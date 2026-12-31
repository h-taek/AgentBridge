// 표의 뒤쪽 훑기. 문서를 덩이로 나눠 줄 수 · 행 · 열 · 읽을 수 없는 줄을 센다. 일꾼(worker.ts)이 돌린다. 덩이마다 결과를 따로 두므로, 고친 뒤에는
// 그 덩이만 다시 훑는다(rows.ts).
import { fieldText, Fields, isNumeric, Items, LIST, NUMBER, OBJECT, openedAt, readFields, readItems, readLine, STRING, unquote, WORD, type Kind } from './cells';

export type Format = 'csv' | 'tsv' | 'jsonl';

/** 파일 이름으로 표의 형식을 고른다. 표로 보지 않는 파일이면 null이다. */
export function formatOf(path: string): Format | null {
  const ext = /\.(csv|tsv|jsonl|ndjson)$/i.exec(path)?.[1].toLowerCase();
  return ext === 'ndjson' ? 'jsonl' : ((ext as Format | undefined) ?? null);
}

export const delimOf = (format: Format): string => (format === 'csv' ? ',' : '\t');

/** 덩이 하나를 훑은 결과. 줄은 덩이의 첫 줄을 0으로 센다. */
export interface Sum {
  lines: number;
  /** 이 덩이에서 시작하는 행의 수. */
  rows: number;
  /** 행이 시작하는 줄들. 모든 줄이 행이면 null이다(칸 안에 줄바꿈이 없다). */
  starts: Uint32Array | null;
  /** 따옴표 안에서 시작했다 · 끝났다. */
  openIn: boolean;
  openOut: boolean;
  /** 끝까지 닫히지 않은 따옴표가 든 행의 줄. 앞 덩이에서 열렸거나 없으면 -1이다. */
  openLine: number;
  /** 그 따옴표가 있는 줄. 행의 첫 줄이 아닐 수 있다. 앞 덩이에 있거나 없으면 -1이다. */
  openAt: number;
  /** 읽을 수 없는 행의 수. */
  bad: number;
  /** 열(JSONL은 이름, CSV는 자리 번호)과 그 열에서 본 값의 수, 그 가운데 수와 글의 수. */
  keys: string[];
  seen: Uint32Array;
  numbers: Uint32Array;
  strings: Uint32Array;
  /** 앞쪽 행들에서 본 가장 긴 값의 폭(숫자 한 글자가 1). */
  units: Float32Array;
}

/** 폭을 재는 행의 수와, 재는 글자 수. */
const SAMPLE = 100;
const SAMPLE_CHARS = 60;

/** 글의 폭. 한글 · 한자처럼 넓은 글자는 한 글자 반으로 친다. */
export function unitsOf(text: string): number {
  let n = 0;
  for (let i = 0; i < text.length; i++) n += text.charCodeAt(i) >= 0x1100 ? 1.5 : 1;
  return n;
}

/** 줄여 보인 묶음: `{ model, stop … }`, `[ 3 ]`. */
export function brief(s: string, from: number, kind: Kind): string {
  const items = new Items();
  readItems(s, from, items);
  if (kind === LIST) return `[ ${items.count} ]`;
  const names = Array.from({ length: Math.min(3, items.count) }, (_, i) => unquote(s, items.nameFrom[i], items.nameTo[i], SAMPLE_CHARS));
  return names.length ? `{ ${names.join(', ')}${items.count > 3 ? ' …' : ''} }` : '{ }';
}

/** 닫히지 않은 따옴표 때문에 읽을 수 없는 행이 차지하는 줄들(끝 포함). */
export interface Broken {
  from: number;
  to: number;
}

/** `p`가 든 줄부터 `count`줄 뒤가 시작하는 자리(글이 끝나면 글의 길이 + 1). */
export function endOfLines(s: string, p: number, count: number): number {
  for (; count > 0; count--) {
    const end = s.indexOf('\n', p);
    if (end < 0) return s.length + 1;
    p = end + 1;
  }
  return p;
}

/** `from`부터 `to` 앞까지의 줄바꿈 수. */
function newlines(s: string, from: number, to: number): number {
  let n = 0;
  for (let at = s.indexOf('\n', from); at >= 0 && at < to; at = s.indexOf('\n', at + 1)) n++;
  return n;
}

/** 열마다 센 것. */
class Columns {
  readonly keys: string[] = [];
  readonly seen: number[] = [];
  readonly numbers: number[] = [];
  readonly strings: number[] = [];
  readonly units: number[] = [];

  add(key: string): number {
    this.seen.push(0);
    this.numbers.push(0);
    this.strings.push(0);
    this.units.push(0);
    return this.keys.push(key) - 1;
  }

  done(rest: Omit<Sum, 'keys' | 'seen' | 'numbers' | 'strings' | 'units'>): Sum {
    return {
      ...rest,
      keys: this.keys,
      seen: Uint32Array.from(this.seen),
      numbers: Uint32Array.from(this.numbers),
      strings: Uint32Array.from(this.strings),
      units: Float32Array.from(this.units),
    };
  }
}

/** `start`부터 `size`글자를 넘기는 첫 줄까지 훑는다. 다음 덩이가 시작하는 자리를 함께 돌려준다. */
function scanLines(s: string, start: number, size: number): { sum: Sum; next: number } {
  const cols = new Columns();
  const ids = new Map<string, number>();
  // 줄마다 열의 순서가 거의 같다. 앞 줄의 같은 자리에 있던 이름과 견줘 보고, 다를 때만 찾는다.
  const lastRaw: string[] = [];
  const lastId: number[] = [];
  const items = new Items();
  let [p, lines, bad] = [start, 0, 0];
  while (p <= s.length && (lines === 0 || p - start < size)) {
    const kind = readLine(s, p, items);
    if (kind === 0) bad++;
    else {
      for (let i = 0; i < items.count; i++) {
        const [from, to] = [items.nameFrom[i], items.nameTo[i]];
        let id: number;
        if (from >= 0 && lastRaw[i]?.length === to - from && s.startsWith(lastRaw[i], from)) id = lastId[i];
        else {
          const key = from >= 0 ? unquote(s, from, to) : kind === LIST ? String(i) : '';
          id = ids.get(key) ?? -1;
          if (id < 0) ids.set(key, (id = cols.add(key)));
          lastRaw[i] = from >= 0 ? s.slice(from, to) : '';
          lastId[i] = id;
        }
        const type = items.kind[i];
        // null은 값이 없는 것이라 열의 종류를 정하지 않는다.
        if (type !== WORD || s.charCodeAt(items.from[i]) !== 110) cols.seen[id]++;
        if (type === NUMBER) cols.numbers[id]++;
        else if (type === STRING) cols.strings[id]++;
        if (lines < SAMPLE) {
          const text =
            type === STRING ? unquote(s, items.from[i], items.to[i], SAMPLE_CHARS) : type === OBJECT || type === LIST ? brief(s, items.from[i], type) : s.slice(items.from[i], items.to[i]);
          cols.units[id] = Math.max(cols.units[id], unitsOf(text));
        }
      }
    }
    const end = s.indexOf('\n', p);
    lines++;
    p = end < 0 ? s.length + 1 : end + 1;
  }
  return { sum: cols.done({ lines, rows: lines, starts: null, openIn: false, openOut: false, openLine: -1, openAt: -1, bad }), next: p };
}

/**
 * CSV를 훑는다. 덩이는 행이 끝나는 곳에서 끊는다. `broken`은 닫히지 않은 따옴표가 있어 읽을 수 없는 행이다 — 따옴표가 있는 줄까지만 한 행으로
 * 치고 다음 줄부터 다시 읽는다. 글의 끝(`last`가 아니면 뒤에 글이 더 있다)에 걸린 행은 남겨 두어 다음 글에서 처음부터 읽는다. 글 하나보다
 * 긴 행만 따옴표 안인 채로 잇는다. 훑은 것이 없으면 null이다.
 */
function scanFields(s: string, start: number, size: number, format: Format, open: boolean, broken: Broken | null, last: boolean, head: boolean): { sum: Sum; next: number } | null {
  const [delim, quotes] = [delimOf(format).charCodeAt(0), format === 'csv'];
  const cols = new Columns();
  const starts: number[] = [];
  const fields = new Fields();
  const openIn = open;
  let [p, lines, bad, openLine, openAt] = [start, 0, 0, -1, -1];
  while (p <= s.length && (lines === 0 || p - start < size)) {
    const isRow = !open;
    let next: number;
    if (isRow && lines === broken?.from) {
      bad++;
      next = endOfLines(s, p, broken.to - broken.from + 1);
    } else {
      next = readFields(s, p, delim, quotes, isRow ? fields : null, open);
      if (next < 0) {
        if (isRow && !last && p > 0) break;
        if (isRow) openLine = lines;
        if (openedAt() >= 0) openAt = lines + newlines(s, p, openedAt());
        open = true;
        next = s.length + 1;
      } else {
        open = false;
        for (let i = 0; isRow && i < fields.count; i++) {
          if (i === cols.keys.length) cols.add('');
          const [from, to] = [fields.from[i], fields.to[i]];
          if (from === to) continue;
          // 열 이름은 폭만 본다.
          if (!head || lines > 0) {
            cols.seen[i]++;
            if (isNumeric(s, from, to)) cols.numbers[i]++;
          }
          if (starts.length < SAMPLE) cols.units[i] = Math.max(cols.units[i], unitsOf(fieldText(s, from, to, fields.close[i], SAMPLE_CHARS)));
        }
      }
    }
    if (isRow) starts.push(lines);
    // 따옴표 안의 줄바꿈도 줄로 센다.
    for (let n = s.indexOf('\n', p); n >= 0 && n < next - 1; n = s.indexOf('\n', n + 1)) lines++;
    lines++;
    p = next;
  }
  if (lines === 0) return null;
  const rows = starts.length;
  return { sum: cols.done({ lines, rows, starts: rows === lines ? null : Uint32Array.from(starts), openIn, openOut: open, openLine, openAt, bad }), next: p };
}

export interface ScanOptions {
  /** 따옴표 안에서 시작한다. */
  open?: boolean;
  /** 읽을 수 없는 행(이 글의 첫 줄이 0). */
  broken?: Broken | null;
  /** 이 글 뒤에 글이 더 없다. */
  last?: boolean;
  /** 첫 줄이 열 이름이다(CSV의 첫 글). */
  head?: boolean;
  /** 덩이의 크기. */
  size?: number;
}

/** 글을 덩이로 나눠 훑는다. 글이 행 가운데서 끝나면 그 행 앞까지만 훑는다(결과의 줄 수로 안다). */
export function scan(format: Format, s: string, { open = false, broken = null, last = true, head = false, size = 1 << 20 }: ScanOptions = {}): Sum[] {
  const out: Sum[] = [];
  let line = 0;
  for (let p = 0; p <= s.length; ) {
    const part = format === 'jsonl' ? scanLines(s, p, size) : scanFields(s, p, size, format, open, broken && { from: broken.from - line, to: broken.to - line }, last, head && p === 0);
    if (!part) break;
    out.push(part.sum);
    open = part.sum.openOut;
    line += part.sum.lines;
    // 뒤에 글이 더 있는데 행 가운데서 멈췄다.
    if (part.next === p) break;
    p = part.next;
  }
  return out;
}
