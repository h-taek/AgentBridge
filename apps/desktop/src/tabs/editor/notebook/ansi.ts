// 노트북 출력의 색 코드(ANSI SGR)를 색 조각으로 나눈다. 스트림 · 오류 추적(traceback)이 쓴다. 색은 VS Code 터미널 기본 팔레트다.

export interface Span {
  text: string;
  fg?: string;
  bg?: string;
  bold?: boolean;
}

const BASE = ['#000000', '#cd3131', '#0dbc79', '#e5e510', '#2472c8', '#bc3fbc', '#11a8cd', '#e5e5e5'];
const BRIGHT = ['#666666', '#f14c4c', '#23d18b', '#f5f543', '#3b8eea', '#d670d6', '#29b8db', '#e5e5e5'];

/** 256색 번호 → 색. */
function color256(n: number): string | undefined {
  if (n < 8) return BASE[n];
  if (n < 16) return BRIGHT[n - 8];
  if (n < 232) {
    const v = n - 16;
    const c = (x: number) => (x === 0 ? 0 : 55 + x * 40);
    return `rgb(${c(Math.floor(v / 36))},${c(Math.floor(v / 6) % 6)},${c(v % 6)})`;
  }
  if (n < 256) {
    const g = 8 + (n - 232) * 10;
    return `rgb(${g},${g},${g})`;
  }
  return undefined;
}

/** 글을 색 조각으로. SGR이 아닌 제어 순서(커서 이동 등)는 버린다. */
export function parseAnsi(input: string): Span[] {
  const out: Span[] = [];
  let style: Omit<Span, 'text'> = {};
  const re = /\x1b\[([0-9;]*)([A-Za-z])/g;
  let at = 0;
  const push = (text: string) => {
    if (text) out.push({ text, ...style });
  };
  for (let m = re.exec(input); m; m = re.exec(input)) {
    push(input.slice(at, m.index));
    at = re.lastIndex;
    if (m[2] !== 'm') continue;
    const codes = m[1] === '' ? [0] : m[1].split(';').map(Number);
    for (let i = 0; i < codes.length; i++) {
      const c = codes[i];
      if (c === 0) style = {};
      else if (c === 1) style = { ...style, bold: true };
      else if (c === 22) style = { ...style, bold: undefined };
      else if (c >= 30 && c <= 37) style = { ...style, fg: BASE[c - 30] };
      else if (c >= 90 && c <= 97) style = { ...style, fg: BRIGHT[c - 90] };
      else if (c >= 40 && c <= 47) style = { ...style, bg: BASE[c - 40] };
      else if (c >= 100 && c <= 107) style = { ...style, bg: BRIGHT[c - 100] };
      else if (c === 39) style = { ...style, fg: undefined };
      else if (c === 49) style = { ...style, bg: undefined };
      else if ((c === 38 || c === 48) && codes[i + 1] === 5) {
        const v = color256(codes[i + 2]);
        style = c === 38 ? { ...style, fg: v } : { ...style, bg: v };
        i += 2;
      } else if ((c === 38 || c === 48) && codes[i + 1] === 2) {
        const v = `rgb(${codes[i + 2]},${codes[i + 3]},${codes[i + 4]})`;
        style = c === 38 ? { ...style, fg: v } : { ...style, bg: v };
        i += 4;
      }
    }
  }
  push(input.slice(at));
  return out;
}
