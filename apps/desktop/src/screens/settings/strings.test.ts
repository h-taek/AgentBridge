// 설정 문구 짝과 검색 키. 파일과 검색 목록이 어긋나면 화면에 키 이름이 그대로 보이거나 검색이 빠진다.
import { describe, expect, it } from 'vitest';
import en from '../../i18n/settings.en.json';
import ko from '../../i18n/settings.ko.json';
import { PAGE_KEYS, PAGE_GROUPS } from './model';

describe('settings strings', () => {
  // 잡는 결함: 한쪽 언어에만 키가 있거나 {자리}가 한쪽에서 빠져 값 없는 문구가 뜬다.
  it('has the same keys and placeholders in ko and en', () => {
    expect(Object.keys(ko).sort()).toEqual(Object.keys(en).sort());
    const holes = (s: string) => (s.match(/\{\w+\}/g) ?? []).sort();
    for (const k of Object.keys(ko) as (keyof typeof ko)[]) expect(holes(en[k]), k).toEqual(holes(ko[k]));
  });

  // 잡는 결함: 검색에 쓰는 키(페이지 · 줄 이름)가 문구 파일에 없어 검색이 그 줄을 찾지 못한다.
  it('has every page and row key the search reads', () => {
    const keys = new Set(Object.keys(ko));
    const pages = PAGE_GROUPS.flatMap((g) => g.pages);
    for (const p of pages) {
      for (const k of PAGE_KEYS[p]) expect(keys.has(k.replace(/^settings\./, '')), `${p}: ${k}`).toBe(true);
    }
  });
});
