// 표의 행 하나를 읽는다. 값을 객체로 풀지 않고 글 안의 자리만 적는다 — 큰 정수 · 지수 표기 · 이스케이프가 원문 그대로 남고, 긴 줄도 두 벌이
// 되지 않는다. 뒤쪽 훑기(scan.ts)와 화면 그리기 · 고치기가 같은 읽기를 쓴다.

export const [STRING, NUMBER, WORD, OBJECT, LIST] = [1, 2, 3, 4, 5];
/** 값의 종류. WORD는 true · false · null이다. */
export type Kind = number;

const isSpace = (c: number) => c === 32 || c === 9 || c === 13;
const isDigit = (c: number) => c >= 48 && c <= 57;
const isHex = (c: number) => isDigit(c) || (c >= 97 && c <= 102) || (c >= 65 && c <= 70);

/** 다음에 읽을 자리. 읽기는 글자마다 불리므로 객체를 만들지 않는다. */
let at = 0;

const space = (s: string) => {
  while (isSpace(s.charCodeAt(at))) at++;
};

/** `at`의 따옴표부터 닫는 따옴표 뒤까지. */
function string(s: string): boolean {
  for (;;) {
    let c = s.charCodeAt(++at);
    if (c === 34) {
      at++;
      return true;
    }
    if (c === 92) {
      c = s.charCodeAt(++at);
      if (c === 117) {
        for (let i = 0; i < 4; i++) if (!isHex(s.charCodeAt(++at))) return false;
      } else if (c !== 34 && c !== 92 && c !== 47 && c !== 98 && c !== 102 && c !== 110 && c !== 114 && c !== 116) return false;
    } else if (!(c >= 32)) return false; // 제어 글자, 줄 끝(NaN 포함)
  }
}

function digits(s: string): boolean {
  if (!isDigit(s.charCodeAt(at))) return false;
  while (isDigit(s.charCodeAt(at))) at++;
  return true;
}

function number(s: string): boolean {
  if (s.charCodeAt(at) === 45) at++;
  if (s.charCodeAt(at) === 48) at++;
  else if (!digits(s)) return false;
  if (s.charCodeAt(at) === 46 && (at++, !digits(s))) return false;
  const c = s.charCodeAt(at);
  if (c !== 101 && c !== 69) return true;
  const sign = s.charCodeAt(++at);
  if (sign === 43 || sign === 45) at++;
  return digits(s);
}

const WORDS = ['true', 'false', 'null'];

/** 묶음이 아닌 값. 틀렸으면 0이다. */
function scalar(s: string): Kind {
  const c = s.charCodeAt(at);
  if (c === 34) return string(s) ? STRING : 0;
  if (c === 45 || isDigit(c)) return number(s) ? NUMBER : 0;
  for (const word of WORDS) {
    if (s.startsWith(word, at)) {
      at += word.length;
      return WORD;
    }
  }
  return 0;
}

/** 이름과 쌍점. */
function name(s: string): boolean {
  if (s.charCodeAt(at) !== 34 || !string(s)) return false;
  space(s);
  if (s.charCodeAt(at) !== 58) return false;
  at++;
  space(s);
  return true;
}

/** 값 하나를 끝까지 지난다. 깊이는 부름이 아니라 배열로 세어, 아주 깊은 값에도 넘치지 않는다. */
function skip(s: string): Kind {
  const start = s.charCodeAt(at);
  if (start !== 123 && start !== 91) return scalar(s);
  const closers: number[] = [];
  let first: Kind = 0;
  for (;;) {
    const c = s.charCodeAt(at);
    let kind: Kind;
    if (c === 123 || c === 91) {
      kind = c === 123 ? OBJECT : LIST;
      at++;
      space(s);
      closers.push(c + 2);
      if (s.charCodeAt(at) !== c + 2) {
        if (kind === OBJECT && !name(s)) return 0;
        first ||= kind;
        continue;
      }
    } else if (!(kind = scalar(s))) return 0;
    first ||= kind;
    for (;;) {
      if (closers.length === 0) return first;
      space(s);
      const next = s.charCodeAt(at);
      const closer = closers[closers.length - 1];
      if (next === closer) {
        at++;
        closers.pop();
        if (closers.length === 0) return first;
        continue;
      }
      if (next !== 44) return 0;
      at++;
      space(s);
      if (closer === 125 && !name(s)) return 0;
      break;
    }
  }
}

/** 묶음 하나의 바로 아래 값들. 배열을 다시 쓴다. */
export class Items {
  count = 0;
  /** 이름의 자리(따옴표 포함). 목록의 값이면 -1이다. */
  readonly nameFrom: number[] = [];
  readonly nameTo: number[] = [];
  readonly kind: Kind[] = [];
  readonly from: number[] = [];
  readonly to: number[] = [];
}

/**
 * `start`의 값 하나를 읽고 `out`에 바로 아래 값들의 자리를 적는다. 값의 종류를 돌려주고, 읽을 수 없으면 0이다. 묶음이 아니면 그 값 하나를 이름
 * 없이 적는다. `end`는 읽은 뒤의 자리다.
 */
export function readItems(s: string, start: number, out: Items): { kind: Kind; end: number } {
  at = start;
  out.count = 0;
  space(s);
  const c = s.charCodeAt(at);
  const add = (nameFrom: number, nameTo: number) => {
    const n = out.count;
    const from = at;
    const kind = skip(s);
    if (!kind) return false;
    out.nameFrom[n] = nameFrom;
    out.nameTo[n] = nameTo;
    out.kind[n] = kind;
    out.from[n] = from;
    out.to[n] = at;
    out.count++;
    return true;
  };
  if (c !== 123 && c !== 91) return { kind: add(-1, -1) ? out.kind[0] : 0, end: at };
  const wrong = { kind: 0, end: at };
  at++;
  space(s);
  if (s.charCodeAt(at) === c + 2) at++;
  else {
    for (;;) {
      let [nameFrom, nameTo] = [-1, -1];
      if (c === 123) {
        nameFrom = at;
        if (s.charCodeAt(at) !== 34 || !string(s)) return wrong;
        nameTo = at;
        space(s);
        if (s.charCodeAt(at) !== 58) return wrong;
        at++;
        space(s);
      }
      if (!add(nameFrom, nameTo)) return wrong;
      space(s);
      const next = s.charCodeAt(at++);
      if (next === c + 2) break;
      if (next !== 44) return wrong;
      space(s);
    }
  }
  return { kind: c === 123 ? OBJECT : LIST, end: at };
}

/** `start`에서 시작하는 줄이 JSON 값 하나인가. 읽은 자리는 `out`에, 종류를 돌려준다. 빈 줄이면 -1, 읽을 수 없으면 0이다. */
export function readLine(s: string, start: number, out: Items): Kind {
  at = start;
  space(s);
  const c = s.charCodeAt(at);
  if (c === 10 || c !== c) {
    out.count = 0;
    return -1;
  }
  const { kind } = readItems(s, at, out);
  if (!kind) return 0;
  space(s);
  const after = s.charCodeAt(at);
  return after === 10 || after !== after ? kind : 0;
}

/** JSON 값 하나로 된 글인가(줄바꿈은 빈칸으로 본다). */
export function isJson(text: string): boolean {
  const s = text.replaceAll('\n', ' ');
  return readLine(s, 0, new Items()) > 0;
}

// ─── 따옴표 풀기 ───

/** JSON 글(따옴표 포함)을 푼다. `most`를 주면 앞에서 그만큼만 푼다(화면에 보이는 만큼). */
export function unquote(s: string, from: number, to: number, most = Infinity): string {
  let end = to - 1;
  if (end - from - 1 > most) {
    // 이스케이프의 가운데를 자르지 않는다: 자를 자리 앞 여섯 글자 안의 역슬래시를 앞에서부터 짝지어 본다.
    end = from + 1 + most;
    let back = end;
    while (back > from + 1 && end - back < 6) back--;
    while (back > from + 1 && s.charCodeAt(back - 1) === 92) back--;
    for (let p = back; p < end; ) {
      const size = s.charCodeAt(p) !== 92 ? 1 : s.charCodeAt(p + 1) === 117 ? 6 : 2;
      if (p + size > end) end = p;
      p += size;
    }
  }
  const raw = s.slice(from + 1, end);
  return raw.includes('\\') ? (JSON.parse(`"${raw}"`) as string) : raw;
}

// ─── CSV ───

/** CSV 한 행의 칸들. 자리는 따옴표를 포함한다. */
export class Fields {
  count = 0;
  readonly from: number[] = [];
  readonly to: number[] = [];
  /** 따옴표로 연 칸의 닫는 따옴표 자리. 따옴표로 열지 않았으면 -1이다. */
  readonly close: number[] = [];
}

/** `readFields`가 마지막으로 연 따옴표의 자리. 연 적이 없으면 -1이다. */
let opened = -1;
export const openedAt = (): number => opened;

/**
 * `start`에서 시작하는 CSV 한 행을 읽고 다음 행이 시작하는 자리를 돌려준다(글이 끝났으면 글의 길이 + 1). 따옴표가 닫히지 않은 채 글이 끝나면
 * -1이다. `open`이면 따옴표 안에서 시작한다. `quotes`가 아니면(TSV) 따옴표도 보통 글자다.
 */
export function readFields(s: string, start: number, delim: number, quotes: boolean, out: Fields | null, open = false): number {
  let n = 0;
  let p = start;
  opened = -1;
  for (;;) {
    const from = p;
    let close = -1;
    if (open || (quotes && s.charCodeAt(p) === 34)) {
      if (!open) opened = p++;
      open = false;
      for (;;) {
        close = s.indexOf('"', p);
        if (close < 0) return -1;
        if (s.charCodeAt(close + 1) !== 34) break;
        p = close + 2;
      }
      p = close + 1;
    }
    let c = s.charCodeAt(p);
    while (c !== delim && c !== 10 && c === c) c = s.charCodeAt(++p);
    if (out) {
      out.from[n] = from;
      out.to[n] = p;
      out.close[n] = close;
      out.count = n + 1;
    }
    n++;
    p++;
    if (c !== delim) return p;
  }
}

/** CSV 칸의 값. `most`를 주면 앞에서 그만큼만 본다. */
export function fieldText(s: string, from: number, to: number, close: number, most = Infinity): string {
  if (close < 0) return s.slice(from, Math.min(to, from + most));
  const end = Math.min(close, from + 1 + most);
  return s.slice(from + 1, end).replaceAll('""', '"') + (end === close ? s.slice(close + 1, to) : '');
}

/** 수로 적은 칸인가. `007`처럼 0으로 시작하는 번호는 수로 보지 않는다. */
export function isNumeric(s: string, from: number, to: number): boolean {
  if (to - from > 40) return false;
  let p = from;
  const sign = s.charCodeAt(p);
  if (sign === 45 || sign === 43) p++;
  const whole = p;
  while (p < to && isDigit(s.charCodeAt(p))) p++;
  let count = p - whole;
  if (count > 1 && s.charCodeAt(whole) === 48) return false;
  if (p < to && s.charCodeAt(p) === 46) {
    const part = ++p;
    while (p < to && isDigit(s.charCodeAt(p))) p++;
    count += p - part;
  }
  if (count === 0) return false;
  if (p < to && (s.charCodeAt(p) | 32) === 101) {
    const e = s.charCodeAt(++p);
    if (e === 45 || e === 43) p++;
    const power = p;
    while (p < to && isDigit(s.charCodeAt(p))) p++;
    if (p === power) return false;
  }
  return p === to;
}
