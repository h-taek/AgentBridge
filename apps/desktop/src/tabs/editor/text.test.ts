// 글 조각(text.ts). 조각의 경계는 읽을 때와 고친 뒤가 서로 다르다.
import { describe, expect, it } from 'vitest';
import { changeOf, decode, encode, joined, sameText, sized, slice, type Text } from './text';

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
});
