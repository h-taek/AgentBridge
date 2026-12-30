// 편집기가 다루는 글. 글자 하나로 만들지 않고 조각의 목록으로 둔다(spec/02 6.3절 — 크기에 상한이 없다). 웹 엔진은 글자 하나가 2^31자를
// 넘지 못하고, Monaco는 글 전체를 글자 하나로 꺼내는 일을 256M자부터 거절한다. 조각은 이어 붙이면 글이 된다. 나눈 자리에는 뜻이 없다.
export type Text = readonly string[];

export const lengthOf = (text: Text): number => text.reduce((n, piece) => n + piece.length, 0);

/** 글자 하나로. 작은 글이나 글자 하나가 꼭 있어야 하는 곳(노트북, md 미리보기)에만 쓴다. */
export const joined = (text: Text): string => (text.length === 1 ? text[0] : text.join(''));

const part = (s: string, from: number, size: number) => (from === 0 && size === s.length ? s : s.slice(from, from + size));

/** 앞에서부터 같은 글자 수. 조각째 견주다가 다른 조각만 반씩 좁힌다. */
function commonStart(a: Text, b: Text): number {
  let same = 0;
  let [i, j, x, y] = [0, 0, 0, 0];
  while (i < a.length && j < b.length) {
    const size = Math.min(a[i].length - x, b[j].length - y);
    if (part(a[i], x, size) !== part(b[j], y, size)) {
      let low = 0;
      let high = size;
      while (high - low > 1) {
        const mid = (low + high) >> 1;
        if (a[i].slice(x + low, x + mid) === b[j].slice(y + low, y + mid)) low = mid;
        else high = mid;
      }
      return same + low;
    }
    same += size;
    x += size;
    y += size;
    if (x === a[i].length) [i, x] = [i + 1, 0];
    if (y === b[j].length) [j, y] = [j + 1, 0];
  }
  return same;
}

/** 뒤에서부터 같은 글자 수(`limit`까지만). */
function commonEnd(a: Text, b: Text, limit: number): number {
  let same = 0;
  let [i, j] = [a.length - 1, b.length - 1];
  let [x, y] = [a[i]?.length ?? 0, b[j]?.length ?? 0];
  while (i >= 0 && j >= 0 && same < limit) {
    const size = Math.min(x, y, limit - same);
    if (part(a[i], x - size, size) !== part(b[j], y - size, size)) {
      let low = 0;
      let high = size;
      while (high - low > 1) {
        const mid = (low + high) >> 1;
        if (a[i].slice(x - mid, x - low) === b[j].slice(y - mid, y - low)) low = mid;
        else high = mid;
      }
      return same + low;
    }
    same += size;
    x -= size;
    y -= size;
    if (x === 0) x = a[--i]?.length ?? 0;
    if (y === 0) y = b[--j]?.length ?? 0;
  }
  return same;
}

export const sameText = (a: Text, b: Text): boolean => {
  const size = lengthOf(a);
  return size === lengthOf(b) && commonStart(a, b) === size;
};

/** `from`부터 `to` 앞까지의 조각. */
export function slice(text: Text, from: number, to: number): string[] {
  const out: string[] = [];
  let at = 0;
  for (const piece of text) {
    if (at >= to) break;
    const end = at + piece.length;
    if (end > from) out.push(piece.slice(Math.max(0, from - at), to - at));
    at = end;
  }
  return out;
}

const isLow = (code: number) => code >= 0xdc00 && code <= 0xdfff;

/** `old`를 `next`로 바꾸는 가장 좁은 한 군데: 옛 글의 `start`~`end`를 `insert`로 바꾼다. 같으면 null. */
export function changeOf(old: Text, next: Text): { start: number; end: number; insert: string[] } | null {
  const [oldSize, newSize] = [lengthOf(old), lengthOf(next)];
  let start = commonStart(old, next);
  if (start === oldSize && start === newSize) return null;
  let tail = commonEnd(old, next, Math.min(oldSize, newSize) - start);
  // 두 글자로 이루어진 문자(이모지 등)의 가운데를 자르지 않는다.
  const codeAt = (text: Text, at: number) => slice(text, at, at + 1)[0]?.charCodeAt(0) ?? 0;
  if (start > 0 && (isLow(codeAt(old, start)) || isLow(codeAt(next, start)))) start--;
  if (tail > 0 && isLow(codeAt(old, oldSize - tail))) tail--;
  return { start, end: oldSize - tail, insert: slice(next, start, newSize - tail) };
}

function count(s: string, char: string): number {
  let n = 0;
  for (let at = s.indexOf(char); at !== -1; at = s.indexOf(char, at + 1)) n++;
  return n;
}

/** 디스크의 글을 화면의 글(줄 끝 LF, BOM 없음)과 되돌려 쓸 때 필요한 것으로 나눈다. */
export interface Decoded {
  text: Text;
  /** 파일이 쓰는 줄 끝: 가장 많은 쪽(같으면 LF). 섞여 있으면 많은 쪽으로 통일해 저장한다. */
  eol: string;
  bom: boolean;
}

export function decode(raw: Text): Decoded {
  const bom = raw[0]?.startsWith('\ufeff') ?? false;
  const pieces = bom ? [raw[0].slice(1), ...raw.slice(1)] : raw;
  if (!pieces.some((p) => p.includes('\r'))) return { text: pieces, eol: '\n', bom };
  // `\r`과 `\n`이 두 조각으로 갈리지 않게 끝의 `\r`을 다음 조각으로 넘긴다.
  let [held, crlf, cr, lf] = ['', 0, 0, 0];
  const text = pieces.map((piece, i) => {
    let s = held + piece;
    held = '';
    if (i < pieces.length - 1 && s.endsWith('\r')) {
      held = '\r';
      s = s.slice(0, -1);
    }
    const [allCr, allLf, lfOnly] = [count(s, '\r'), count(s, '\n'), s.replace(/\r\n?/g, '\n')];
    const pairs = s.length - lfOnly.length;
    crlf += pairs;
    cr += allCr - pairs;
    lf += allLf - pairs;
    return lfOnly;
  });
  return { text, eol: crlf > lf && crlf >= cr ? '\r\n' : cr > lf && cr > crlf ? '\r' : '\n', bom };
}

/** 화면의 글을 디스크의 글로 되돌린다. 한 조각씩 만들어 큰 파일이 통째로 두 벌이 되지 않는다. */
export function* encode(text: Text, { eol, bom }: Pick<Decoded, 'eol' | 'bom'>): Generator<string> {
  if (bom) yield '\ufeff';
  for (const piece of text) yield eol === '\n' ? piece : piece.replaceAll('\n', eol);
}

/** 조각을 `size` 글자 안팎으로 다시 나눈다. 두 글자로 이루어진 문자의 가운데는 자르지 않는다. */
export function* sized(pieces: Iterable<string>, size: number): Generator<string> {
  let held: string[] = [];
  let length = 0;
  for (const piece of pieces) {
    held.push(piece);
    length += piece.length;
    if (length < size) continue;
    const all = held.join('');
    let at = 0;
    while (all.length - at >= size) {
      const end = at + size - (isLow(all.charCodeAt(at + size)) || (all.charCodeAt(at + size - 1) & 0xfc00) === 0xd800 ? 1 : 0);
      yield all.slice(at, end);
      at = end;
    }
    held = [all.slice(at)];
    length = all.length - at;
  }
  const rest = held.join('');
  if (rest) yield rest;
}
