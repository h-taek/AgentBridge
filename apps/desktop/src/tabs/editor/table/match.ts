// 표에서 찾기와 바꾸기. 원문이 아니라 셀에 보이는 값에서 찾는다 — JSON의 열 이름과 따옴표는 걸리지 않고, `\ud55c`로 적힌 한글도 걸린다.
// 찾는 규칙(대/소문자 · 단어 단위 · 정규식)은 편집기와 같은 Monaco의 것이다. 일꾼과 화면이 함께 쓴다.
import { Searcher, SearchParams } from 'monaco-editor/editor/common/model/textModelSearch.js';
import { USUAL_WORD_SEPARATORS } from 'monaco-editor/editor/common/core/wordHelper.js';
import { parseReplaceString, ReplacePattern } from 'monaco-editor/editor/contrib/find/browser/replacePattern.js';
import { fieldText, Fields, Items, LIST, OBJECT, readFields, readLine, STRING, unquote } from './cells';
import { fieldRaw, jsonRaw, swapString, type Swap } from './raw';
import { delimOf, endOfLines, type Broken, type Format } from './scan';

export interface Query {
  search: string;
  regexp: boolean;
  wholeWord: boolean;
  caseSensitive: boolean;
}

/** 찾은 자리들. 앞에서부터이고, 셀 하나에 여럿이면 여럿이다. */
export interface Hits {
  /** 행이 시작하는 줄(글의 첫 줄이 0). */
  lines: Uint32Array;
  /** 열: CSV는 자리, JSONL은 `keys`의 자리. 읽을 수 없는 줄이면 -1이다. */
  cols: Int32Array;
  keys: string[];
}

/** 글에서 찾은 자리들을 차례로 준다. 정규식이 틀렸으면 null이다. */
export function searcher(q: Query): ((text: string) => Generator<RegExpExecArray>) | null {
  const parsed = new SearchParams(q.search, q.regexp, q.caseSensitive, q.wholeWord ? USUAL_WORD_SEPARATORS : null).parseSearchRequest();
  if (!parsed) return null;
  const s = new Searcher(parsed.wordSeparators, parsed.regex);
  return function* (text) {
    s.reset(0);
    for (let m = s.next(text); m; m = s.next(text)) yield m;
  };
}

/** 셀의 값에서 찾을 글. 묶음은 안의 글까지 찾는다. */
const nestedText = (raw: string) => raw.replace(/\\u(?!00[01])[0-9a-fA-F]{4}/g, (u) => String.fromCharCode(parseInt(u.slice(2), 16)));

/** `text`의 셀을 모두 지난다. `visit`은 (줄, 열, 값의 자리, 값)을 받는다. `broken`은 읽을 수 없는 행이다. */
function eachCell(
  format: Format,
  text: string,
  broken: Broken | null,
  visit: (line: number, col: number, from: number, to: number, value: () => string, extra: { kind?: number; close?: number; bad?: boolean }) => void,
  keys: string[],
): void {
  let [p, line] = [0, 0];
  const lineEnd = () => {
    const end = text.indexOf('\n', p);
    return end < 0 ? text.length : end;
  };
  const whole = (to: number) => visit(line, -1, p, to, () => text.slice(p, to), { bad: true });
  if (format === 'jsonl') {
    const items = new Items();
    const ids = new Map<string, number>();
    for (; p <= text.length; line++) {
      const end = lineEnd();
      const kind = readLine(text, p, items);
      if (kind === 0) whole(end);
      for (let i = 0; kind > 0 && i < items.count; i++) {
        const key = items.nameFrom[i] >= 0 ? unquote(text, items.nameFrom[i], items.nameTo[i]) : kind === LIST ? String(i) : '';
        let id = ids.get(key);
        if (id === undefined) ids.set(key, (id = keys.push(key) - 1));
        const [from, to, type] = [items.from[i], items.to[i], items.kind[i]];
        visit(line, id, from, to, () => (type === STRING ? unquote(text, from, to) : type === OBJECT || type === LIST ? nestedText(text.slice(from, to)) : text.slice(from, to)), { kind: type });
      }
      p = end + 1;
    }
    return;
  }
  const fields = new Fields();
  const delim = delimOf(format).charCodeAt(0);
  while (p <= text.length) {
    if (line === broken?.from) {
      const next = endOfLines(text, p, broken.to - line + 1);
      whole(next - 1);
      p = next;
      line = broken.to + 1;
      continue;
    }
    const next = readFields(text, p, delim, format === 'csv', fields);
    if (next < 0) {
      const end = lineEnd();
      whole(end);
      p = end + 1;
      line++;
      continue;
    }
    for (let i = 0; i < fields.count; i++) {
      const [from, to, close] = [fields.from[i], fields.to[i], fields.close[i]];
      if (from < to) visit(line, i, from, to, () => fieldText(text, from, to, close), { close });
    }
    for (let n = text.indexOf('\n', p); n >= 0 && n < next - 1; n = text.indexOf('\n', n + 1)) line++;
    line++;
    p = next;
  }
}

/** 행의 경계에서 자른 글에서 찾는다. */
export function findIn(format: Format, text: string, q: Query, broken: Broken | null = null): Hits {
  const find = searcher(q);
  const [lines, cols, keys]: [number[], number[], string[]] = [[], [], []];
  if (find) {
    eachCell(
      format,
      text,
      broken,
      (line, col, _from, _to, value) => {
        for (const _ of find(value())) {
          lines.push(line);
          cols.push(col);
        }
      },
      keys,
    );
  }
  return { lines: Uint32Array.from(lines), cols: Int32Array.from(cols), keys };
}

/** 값에서 찾은 글을 바꾸는 일들. `nth`를 주면 그 번째만 바꾼다. */
function swaps(value: string, find: NonNullable<ReturnType<typeof searcher>>, pattern: ReplacePattern, nth?: number): Swap[] {
  const out: Swap[] = [];
  let n = 0;
  for (const m of find(value)) if (nth === undefined || n++ === nth) out.push({ from: m.index, to: m.index + m[0].length, text: pattern.buildReplaceString(m, false) });
  return out;
}

function swapped(value: string, list: Swap[]): string {
  const out: string[] = [];
  let at = 0;
  for (const { from, to, text } of list) {
    out.push(value.slice(at, from), text);
    at = to;
  }
  return out.join('') + value.slice(at);
}

const finished = (format: Format, old: string, next: string, kind: number | undefined, bad: boolean | undefined) =>
  bad ? next.replaceAll('\n', ' ') : format === 'jsonl' ? jsonRaw(old, kind!, next) : fieldRaw(old, next, format);

/**
 * 셀의 값을 바꿔 글을 새로 쓴다. 바꾸지 않은 글자는 그대로다. `only`를 주면 그 줄 · 열 · 번째 하나만 바꾼다. 바뀐 자리들을 뒤에서부터
 * 이을 수 있게 앞에서부터 준다. 묶음 안을 바꿔 JSON이 깨지면 그 셀은 두고 간다.
 */
export function replaceIn(
  format: Format,
  text: string,
  q: Query,
  replace: string,
  broken: Broken | null = null,
  only?: { line: number; col: number; nth: number },
): { from: number; to: number; raw: string }[] {
  const find = searcher(q);
  const out: { from: number; to: number; raw: string }[] = [];
  if (!find) return out;
  const pattern = q.regexp ? parseReplaceString(replace) : ReplacePattern.fromStaticValue(replace);
  const keys: string[] = [];
  eachCell(
    format,
    text,
    broken,
    (line, col, from, to, value, { kind, bad }) => {
      if (only && (only.line !== line || only.col !== col)) return;
      const old = text.slice(from, to);
      const nested = kind === OBJECT || kind === LIST;
      // 묶음은 원문에서 바꾸고, `\uXXXX`로 적힌 글이 걸렸으면 풀어서 바꾼다.
      let was = nested ? old : value();
      let list = swaps(was, find, pattern, only?.nth);
      if (nested && list.length === 0) list = swaps((was = value()), find, pattern, only?.nth);
      if (list.length === 0) return;
      const raw = kind === STRING ? swapString(old, list) : finished(format, old, swapped(was, list), kind, bad);
      if (raw !== null && raw !== old) out.push({ from, to, raw });
    },
    keys,
  );
  return out;
}
