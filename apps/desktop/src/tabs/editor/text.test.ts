// 글 조각(text.ts). 조각의 경계는 읽을 때와 고친 뒤가 서로 다르다.
import { describe, expect, it } from 'vitest';
import { changeOf, decode, encode, joined, moveOdd, sameText, sized, slice, type Text } from './text';

/** 고칠 곳을 옛 글에 넣어 본다. */
const applied = (old: Text, next: Text) => {
  const c = changeOf(old, next)!;
  return { ...c, insert: joined(c.insert), text: joined([...slice(old, 0, c.start), ...c.insert, ...slice(old, c.end, Infinity)]) };
};

describe('text in pieces', () => {
  // 잡는 결함: 바깥에서 바뀐 글을 넣을 때 조각 경계에서 자리를 잘못 세어 글이 겹치거나 빠진다.
  it('finds the one place that changed whatever the pieces are', () => {
    expect(applied(['가나', '다라', '', '마바'], ['가', '나다X', '라마바'])).toMatchObject({ start: 3, end: 3, insert: 'X' });
    expect(applied(['aaaa'], ['aa', 'a'])).toMatchObject({ text: 'aaa' });
    expect(changeOf(['가나', '다'], ['가', '나다'])).toBeNull();
    expect(sameText(['ab', 'c'], ['a', 'bd'])).toBe(false);
  });

  // 잡는 결함: 앞이나 뒤 절반이 같은 이모지끼리 바뀌면 글자의 반쪽만 바꿔 넣어 깨진 글자가 저장된다.
  it('never splits a character made of two units', () => {
    // 😀 D83D DE00, 😁 D83D DE01(앞이 같다), 🨀 D83E DE00(뒤가 같다)
    expect(applied(['a😀b'], ['a😁b'])).toMatchObject({ start: 1, end: 3, insert: '😁' });
    expect(applied(['a😀b'], ['a🨀b'])).toMatchObject({ start: 1, end: 3, insert: '🨀' });
    const whole = (p: string) => new TextDecoder().decode(new TextEncoder().encode(p)) === p;
    for (const size of [2, 3]) expect([...sized(['a😀', '😀b'], size)].every(whole)).toBe(true);
    expect([...sized(['a😀', '😀b'], 3)].join('')).toBe('a😀😀b');
  });

  // 잡는 결함: 조각 경계에 걸린 CRLF를 두 줄로 세거나, BOM · 줄 끝이 저장할 때 사라진다.
  it('gives back the line ends and the BOM it took off', () => {
    const disk = decode(['\ufeffa\r', '\nb\r\nc', '\r\n']);
    expect([joined(disk.text), disk.eol, disk.bom]).toEqual(['a\nb\nc\n', '\r\n', true]);
    expect([...encode(disk.text, disk)].join('')).toBe('\ufeffa\r\nb\r\nc\r\n');
    expect(decode(['a\r', 'b\r', 'c\n']).eol).toBe('\r');
  });

  // 잡는 결함: 줄 끝이 섞인 파일(Excel의 CSV는 행이 CRLF, 칸 안이 LF다)을 한 글자 고쳐 저장하면 고치지 않은 줄의 줄 끝까지 바뀐다.
  // 기대값: 원본의 글자마다 줄 끝을 그대로 쥐고 같은 자리를 고친 글.
  it('keeps the line ends of lines that were not edited in a mixed file', () => {
    let seed = 5;
    const pick = (n: number) => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) % 65521 % n;
    for (let round = 0; round < 500; round++) {
      const plain = Array.from({ length: 3 + pick(20) }, () => ['a', 'b', '\r\n', '\r\n', '\n', '\r'][pick(6)]).map((c, i, all) => (c === '\n' && all[i - 1] === '\r' ? 'c' : c));
      const cut = pick(plain.join('').length + 1);
      const disk = decode([plain.join('').slice(0, cut), plain.join('').slice(cut)]);
      let { odd } = disk;
      const units = [...plain];
      for (let step = 0; step < 3; step++) {
        const from = pick(units.length + 1);
        const to = Math.min(units.length, from + pick(4));
        const put = ['x', '\n', 'x\ny', ''][pick(4)];
        const line = (at: number) => units.slice(0, at).filter((u) => /[\r\n]/.test(u)).length + 1;
        odd = moveOdd(odd, [{ start: line(from), end: line(to), added: put.split('\n').length - 1 }]);
        units.splice(from, to - from, ...[...put].map((c) => (c === '\n' ? disk.eol : c)));
      }
      // 홀로 있는 `\r` 뒤에 빈 줄을 `\n`으로 끝내면 두 줄이 하나로 읽힌다. 그 줄은 `\r`로 끝낸다.
      units.forEach((u, i) => u === '\n' && units[i - 1] === '\r' && (units[i] = '\r'));
      const text = units.join('').replace(/\r\n?/g, '\n');
      const half = pick(text.length + 1);
      expect([plain, [...encode([text.slice(0, half), text.slice(half)], { ...disk, odd })].join('')]).toEqual([plain, units.join('')]);
    }
  });
});
