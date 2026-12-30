// 아주 큰 JSON을 조각으로 읽고 쓴다(노트북, spec/02 6.3절 — 크기에 상한이 없다). 웹 엔진은 2^30자가 넘는 글자 하나를 JSON으로 읽으면 화면째
// 죽고, 그만큼 긴 글자를 만들지도 못한다. 작은 덩이는 웹 엔진에 맡기고 큰 것만 안으로 들어가며 나눈다.
import { lengthOf, type Text } from '../text';

/** 웹 엔진에 한 번에 맡기는 글자 수. */
const LEAF = 64 * 1024 * 1024;

const [QUOTE, BACKSLASH, OPEN, CLOSE, OPEN_LIST, CLOSE_LIST, COMMA, COLON] = [...'"\\{}[],:'].map((c) => c.charCodeAt(0));

/** 조각들을 이어진 글처럼 읽는다. 앞에서 뒤로 읽을 때 빠르다. */
class Reader {
  readonly length: number;
  private readonly starts: number[] = [];
  private i = 0;

  constructor(private readonly text: Text) {
    let at = 0;
    for (const piece of text) {
      this.starts.push(at);
      at += piece.length;
    }
    this.length = at;
  }

  /** `at`이 든 조각을 지금 조각으로 삼는다. */
  private seek(at: number): void {
    while (at < this.starts[this.i]) this.i--;
    while (at >= this.starts[this.i] + this.text[this.i].length) this.i++;
  }

  code(at: number): number {
    if (at >= this.length) return NaN;
    this.seek(at);
    return this.text[this.i].charCodeAt(at - this.starts[this.i]);
  }

  slice(from: number, to: number): string {
    let out = '';
    for (let at = from; at < to; ) {
      this.seek(at);
      const piece = this.text[this.i];
      const start = this.starts[this.i];
      out += piece.slice(at - start, to - start);
      at = start + piece.length;
    }
    return out;
  }

  /** `at`에서 연 글자가 닫힌 바로 뒤. */
  endOfString(at: number): number {
    for (let from = at + 1; from < this.length; ) {
      this.seek(from);
      const start = this.starts[this.i];
      const hit = this.text[this.i].indexOf('"', from - start);
      if (hit === -1) {
        from = start + this.text[this.i].length;
        continue;
      }
      let slashes = 0;
      while (this.code(start + hit - 1 - slashes) === BACKSLASH) slashes++;
      if (slashes % 2 === 0) return start + hit + 1;
      from = start + hit + 1;
    }
    throw new SyntaxError('Unterminated string in JSON');
  }

  /** `to`가 이스케이프(`\n`, `\u1234`)의 가운데면 그 앞. `from`은 이스케이프의 가운데가 아니다. */
  beforeEscape(from: number, to: number): number {
    for (let p = Math.max(from, to - 5); p < to; p++) {
      if (this.code(p) !== BACKSLASH) continue;
      let run = 1;
      while (p - run >= from && this.code(p - run) === BACKSLASH) run++;
      // 앞의 역슬래시와 짝이 맞으면 글자 `\\`의 뒤쪽이다.
      if (run % 2 === 0) continue;
      if (p + (this.code(p + 1) === 0x75 ? 6 : 2) > to) return p;
    }
    return to;
  }

  /** `at`에서 시작하는 묶음(`{}` · `[]`)이 닫힌 바로 뒤. `most`글자 안에 닫히지 않으면 null이다. */
  endOfGroup(at: number, most: number): number | null {
    let depth = 0;
    for (let p = at; p < this.length && p - at <= most; ) {
      const c = this.code(p);
      if (c === QUOTE) {
        p = this.endOfString(p);
        continue;
      }
      if (c === OPEN || c === OPEN_LIST) depth++;
      else if ((c === CLOSE || c === CLOSE_LIST) && --depth === 0) return p + 1;
      p++;
    }
    return null;
  }

  skipSpace(at: number): number {
    for (;;) {
      const c = this.code(at);
      if (c !== 32 && c !== 10 && c !== 13 && c !== 9) return at;
      at++;
    }
  }
}

/** JSON 글을 읽는다. 답은 `JSON.parse`와 같다. */
export function parseJson(text: Text, leaf = LEAF): unknown {
  if (lengthOf(text) <= leaf) return JSON.parse(text.join(''));
  const r = new Reader(text);
  let at = 0;
  const wrong = () => new SyntaxError(`Unexpected token in JSON at position ${at}`);

  const string = (): string => {
    const end = r.endOfString(at);
    let out = '';
    for (let from = at + 1; from < end - 1; ) {
      const to = Math.min(end - 1, r.beforeEscape(from, from + Math.max(leaf, 16)));
      out += JSON.parse(`"${r.slice(from, to)}"`) as string;
      from = to;
    }
    at = end;
    return out;
  };

  const value = (): unknown => {
    at = r.skipSpace(at);
    const c = r.code(at);
    if (c === QUOTE) return string();
    if (c !== OPEN && c !== OPEN_LIST) {
      const from = at;
      while (at < r.length && !/[\s,\]}]/.test(String.fromCharCode(r.code(at)))) at++;
      return JSON.parse(r.slice(from, at));
    }
    const end = r.endOfGroup(at, leaf);
    if (end !== null) {
      const small = r.slice(at, end);
      at = end;
      return JSON.parse(small);
    }
    const list: unknown[] | null = c === OPEN_LIST ? [] : null;
    const object: Record<string, unknown> = {};
    const close = list ? CLOSE_LIST : CLOSE;
    at = r.skipSpace(at + 1);
    for (let first = true; r.code(at) !== close; first = false) {
      if (!first) {
        if (r.code(at) !== COMMA) throw wrong();
        at = r.skipSpace(at + 1);
      }
      if (list) list.push(value());
      else {
        if (r.code(at) !== QUOTE) throw wrong();
        const key = string();
        at = r.skipSpace(at);
        if (r.code(at) !== COLON) throw wrong();
        at++;
        // 이름이 `__proto__`여도 보통 칸으로 둔다.
        Object.defineProperty(object, key, { value: value(), writable: true, enumerable: true, configurable: true });
      }
      at = r.skipSpace(at);
    }
    at++;
    return list ?? object;
  };

  const out = value();
  at = r.skipSpace(at);
  if (at < r.length) throw wrong();
  return out;
}

/** 글로 쓰면 `most`글자가 넘을 만큼 큰가. 이스케이프로 느는 것을 넉넉히 본다. */
function isBig(value: unknown, most: number): boolean {
  let left = most / 2;
  const visit = (v: unknown): boolean => {
    left -= typeof v === 'string' ? v.length : 8;
    if (left < 0) return true;
    if (typeof v !== 'object' || v === null) return false;
    return Array.isArray(v) ? v.some(visit) : Object.entries(v).some(([k, x]) => ((left -= k.length), visit(x)));
  };
  return visit(value);
}

/** `JSON.stringify(value, null, 1)`과 같은 글을 조각으로 쓴다. `depth`만큼 안에 든 값으로 들여 쓴다. */
export function* writeJson(value: unknown, depth = 0, leaf = LEAF): Generator<string> {
  const plain = typeof value !== 'string' && (typeof value !== 'object' || value === null || Object.keys(value).length === 0);
  if (plain || !isBig(value, leaf)) {
    const text = JSON.stringify(value, null, 1);
    // JSON 글 안의 줄바꿈은 모양을 위한 것뿐이다(글자 안의 것은 `\n`으로 적힌다).
    yield depth === 0 ? text : text.replaceAll('\n', `\n${' '.repeat(depth)}`);
    return;
  }
  if (typeof value === 'string') {
    yield '"';
    for (let from = 0; from < value.length; ) {
      let to = Math.min(value.length, from + Math.max(2, leaf >> 1));
      // 두 글자로 이루어진 문자의 가운데를 자르면 반쪽이 `\ud83d`로 적힌다.
      if (to < value.length && (value.charCodeAt(to - 1) & 0xfc00) === 0xd800) to--;
      yield JSON.stringify(value.slice(from, to)).slice(1, -1);
      from = to;
    }
    yield '"';
    return;
  }
  const inner = `\n${' '.repeat(depth + 1)}`;
  const [open, close] = Array.isArray(value) ? '[]' : '{}';
  yield open;
  let first = true;
  for (const [key, item] of Object.entries(value as object)) {
    if (item === undefined && !Array.isArray(value)) continue;
    yield `${first ? '' : ','}${inner}${Array.isArray(value) ? '' : `${JSON.stringify(key)}: `}`;
    yield* writeJson(item ?? null, depth + 1, leaf);
    first = false;
  }
  yield `\n${' '.repeat(depth)}${close}`;
}
