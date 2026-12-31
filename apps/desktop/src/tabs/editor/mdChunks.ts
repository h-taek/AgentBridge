// 큰 md를 토막으로 나눈다(순수 함수). 토막마다 따로 렌더해 보이는 것만 그린다(mdPreview.tsx). 되도록 제목 앞에서, 없으면 빈 줄에서 자르고,
// 코드 울타리(```) 안에서는 자르지 않는다. 자를 자리가 없으면 아무 데서나 자르되 울타리는 닫고 다시 연다.
import type { Text } from './text';

/** 토막의 크기(글자). 네 배까지는 자를 자리를 찾는다. */
const SIZE = 64 * 1024;

/** 울타리의 시작이나 끝, 제목, 빈 줄. */
const PLACES = /^ {0,3}(`{3,}|~{3,})([^\n]*)$|^#{1,6} |^[ \t]*$/gm;

export function splitMarkdown(text: Text, size = SIZE): string[] {
  const out: string[] = [];
  /** 앞 토막에서 닫지 못한 울타리를 다시 여는 줄. */
  let open = '';
  let rest = '';

  /** `rest`의 앞에서 한 토막을 떼어 낸다. */
  const take = () => {
    let fence = open.trim();
    let blank = -1;
    PLACES.lastIndex = 0;
    let cut = -1;
    for (let m = PLACES.exec(rest); m && m.index < size * 4; m = PLACES.exec(rest)) {
      if (m[1]) {
        if (!fence) fence = m[0].trim();
        else if (m[1][0] === fence[0] && m[1].length >= /^(.)\1*/.exec(fence)![0].length && !m[2].trim()) fence = '';
      } else if (!fence && m.index >= size) {
        if (m[0].startsWith('#')) {
          cut = m.index;
          break;
        }
        if (blank < 0) blank = m.index;
        // 제목이 가까이에 없으면 빈 줄에서 자른다.
        else if (m.index > size * 2) break;
      }
      if (m[0] === '') PLACES.lastIndex++;
    }
    if (cut < 0) cut = blank;
    let close = '';
    let reopen = '';
    if (cut < 0) {
      cut = rest.lastIndexOf('\n', size * 4) + 1;
      if (cut <= 0) cut = size * 4 - (/[\ud800-\udbff]/.test(rest[size * 4 - 1]) ? 1 : 0);
      if (fence) [close, reopen] = [`\n${/^(.)\1*/.exec(fence)![0]}`, `${fence}\n`];
    }
    out.push(open + rest.slice(0, cut) + close);
    open = reopen;
    rest = rest.slice(cut);
  };

  for (const piece of text) {
    rest += piece;
    // 울타리의 끝을 볼 수 있게 넉넉히 쌓아 두고 자른다.
    while (rest.length > size * 5) take();
  }
  if (rest || out.length === 0) out.push(open + rest);
  return out;
}

/** 링크의 뜻을 적은 줄(`[이름]: 주소`). 다른 토막에서도 쓴다. */
export const definitionsIn = (chunk: string): string => (chunk.includes(']:') ? (chunk.match(/^ {0,3}\[[^\]\n]+\]:[^\n]+$/gm) ?? []).join('\n') : '');
