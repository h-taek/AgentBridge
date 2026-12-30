// 셀에 친 글을 파일의 글로 되돌린다. 고치지 않은 글자는 원문 그대로 둔다: 따옴표를 쓰던 칸은 계속 쓰고, 이스케이프는 고친 자리만 새로 적는다.
// JSONL 값의 종류는 고치기 전 값을 따른다.
// - 글이던 값은 무엇을 쳐도 글이다('123'도 글).
// - 수 · 참거짓 · null이던 값은 JSON의 수 · true · false · null로 읽히면 친 그대로(`1e-5`, 큰 정수), 비우면 null, 그 밖은 글이다.
// - 없던 값은 그 열에 글만 있으면 글이고, 아니면 위와 같다.
// - 묶음은 원문을 고치고, JSON으로 읽히는 동안만 문서에 넣는다.
import { isJson, Items, LIST, NUMBER, OBJECT, readLine, STRING, WORD, type Kind } from './cells';
import { delimOf, type Format } from './scan';

/** 앞에서부터 같은 글자 수와, 거기를 빼고 뒤에서부터 같은 글자 수. */
function common(a: string, b: string): [number, number] {
  const most = Math.min(a.length, b.length);
  let head = 0;
  while (head < most && a.charCodeAt(head) === b.charCodeAt(head)) head++;
  let tail = 0;
  while (tail < most - head && a.charCodeAt(a.length - 1 - tail) === b.charCodeAt(b.length - 1 - tail)) tail++;
  return [head, tail];
}

/** CSV · TSV 칸. TSV는 따옴표 규칙이 없어 탭과 줄바꿈을 담지 못한다(빈칸으로 넣는다). */
export function fieldRaw(old: string, value: string, format: Format): string {
  const delim = delimOf(format);
  if (format === 'tsv') return value.replace(/[\t\n]/g, ' ');
  if (!old.startsWith('"') && !value.includes(delim) && !/["\n]/.test(value)) return value;
  return `"${value.replaceAll('"', '""')}"`;
}

/** 글을 JSON 글의 안쪽으로 적는다. `ascii`면 ASCII가 아닌 글자를 `\uXXXX`로 적는다. */
function escaped(text: string, ascii: boolean): string {
  const s = JSON.stringify(text).slice(1, -1);
  return ascii ? s.replace(/[\u0080-\uffff]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, '0')}`) : s;
}

/** 원문이 ASCII가 아닌 글자를 모두 `\uXXXX`로 적었는가. */
const isAscii = (raw: string) => raw.includes('\\u') && !/[\u0080-\uffff]/.test(raw);

/** 값의 `from`~`to`를 `text`로 바꾸는 일. */
export interface Swap {
  from: number;
  to: number;
  text: string;
}

/** JSON 글 `old`(따옴표 포함)의 값에서 `swaps`(앞에서부터)만 바꾼 원문. 나머지는 원문의 글자를 그대로 쓴다. */
export function swapString(old: string, swaps: Swap[]): string {
  const ascii = isAscii(old);
  const out: string[] = [];
  // 값의 자리 → 원문의 자리.
  let [p, n, kept] = [1, 0, 0];
  const to = (count: number) => {
    for (; n < count; n++) p += old.charCodeAt(p) !== 92 ? 1 : old.charCodeAt(p + 1) === 117 ? 6 : 2;
    return p;
  };
  for (const s of swaps) {
    out.push(old.slice(kept, to(s.from)), escaped(s.text, ascii));
    kept = to(s.to);
  }
  return out.join('') + old.slice(kept);
}

function stringRaw(old: string, value: string): string {
  const was = JSON.parse(old) as string;
  const [head, tail] = common(was, value);
  return swapString(old, [{ from: head, to: was.length - tail, text: value.slice(head, value.length - tail) }]);
}

/** 글이 아니던 값에 친 글. */
function scalarRaw(value: string, ascii: boolean): string {
  const text = value.trim();
  if (text === '') return 'null';
  const items = new Items();
  const kind = readLine(text, 0, items);
  return (kind === NUMBER || kind === WORD) && !text.includes('\n') ? text : `"${escaped(value, ascii)}"`;
}

/** JSONL 값. 넣을 수 없는 글(깨진 묶음)이면 null이다. */
export function jsonRaw(old: string, kind: Kind, value: string): string | null {
  if (kind === STRING) return stringRaw(old, value);
  if (kind === OBJECT || kind === LIST) return isJson(value) ? value.trim().replaceAll('\n', ' ') : null;
  return scalarRaw(value, false);
}

/**
 * JSONL 줄에 없던 이름의 값을 더한 원문 조각과 그 자리. 쌍점 · 쉼표 뒤의 빈칸은 그 줄을 따른다. 목록이면 `name`은 자리 번호이고 사이는 null로
 * 채운다. 이름을 더할 수 없는 줄(값 하나뿐인 줄)이면 null이다.
 */
export function adding(line: string, name: string, textOnly: boolean): { at: number; raw: (value: string) => string } | null {
  const items = new Items();
  const kind = readLine(line, 0, items);
  if (kind !== OBJECT && kind !== LIST) return null;
  const n = items.count;
  const at = n ? items.to[n - 1] : line.search(/[{[]/) + 1;
  // 앞 값과 다음 값 사이에서 쉼표 뒤의 빈칸을, 이름과 값 사이에서 쌍점 뒤의 빈칸을 본다.
  const colon = n && kind === OBJECT ? line.slice(items.nameTo[0], items.from[0]) : ': ';
  const comma = n > 1 ? line.slice(items.to[0], kind === OBJECT ? items.nameFrom[1] : items.from[1]) : colon.endsWith(' ') ? ', ' : ',';
  const ascii = isAscii(line);
  let before = n ? comma : '';
  if (kind === OBJECT) before += `"${escaped(name, ascii)}"${colon}`;
  else {
    if (!/^\d+$/.test(name)) return null;
    before += `null${comma}`.repeat(Number(name) - n);
  }
  return { at, raw: (value) => (value === '' ? '' : before + (textOnly ? `"${escaped(value, ascii)}"` : scalarRaw(value, ascii))) };
}

/** 입력 칸은 `\r`을 줄바꿈으로 바꿔 보인다. 고치지 않은 `\r`을 되살린다. `was`는 원래 값, `value`는 입력 칸의 글이다. */
export function keepReturns(was: string, value: string): string {
  if (!was.includes('\r')) return value;
  const shown = was.replace(/\r\n?/g, '\n');
  const [head, tail] = common(shown, value);
  const place = (count: number) => {
    let p = 0;
    for (let n = 0; n < count; n++) p += was.startsWith('\r\n', p) ? 2 : 1;
    return p;
  };
  return was.slice(0, place(head)) + value.slice(head, value.length - tail) + was.slice(place(shown.length - tail));
}

/** 옛 원문을 새 원문으로 바꾸는 가장 좁은 자리. 두 글자로 이루어진 문자의 가운데는 자르지 않는다. */
export function narrow(old: string, next: string): { from: number; to: number; text: string } {
  let [head, tail] = common(old, next);
  const isLow = (code: number) => (code & 0xfc00) === 0xdc00;
  if (head > 0 && (isLow(old.charCodeAt(head)) || isLow(next.charCodeAt(head)))) head--;
  if (tail > 0 && isLow(old.charCodeAt(old.length - tail))) tail--;
  return { from: head, to: old.length - tail, text: next.slice(head, next.length - tail) };
}

