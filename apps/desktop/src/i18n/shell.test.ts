import { describe, expect, it } from 'vitest';
import ko from './shell.ko.json';
import en from './shell.en.json';

describe('shell strings', () => {
  // 잡는 결함: 한쪽 언어에 키가 빠져 다른 언어 문구가 섞여 나오거나, {0} 자리가 한쪽에만 있어 값이 빠진 문구가 뜬다.
  it('has the same keys and placeholders in ko and en', () => {
    expect(Object.keys(ko).sort()).toEqual(Object.keys(en).sort());
    const holes = (s: string) => (s.match(/\{\w+\}/g) ?? []).sort();
    for (const k of Object.keys(ko) as (keyof typeof ko)[]) expect(holes(en[k]), k).toEqual(holes(ko[k]));
  });
});
