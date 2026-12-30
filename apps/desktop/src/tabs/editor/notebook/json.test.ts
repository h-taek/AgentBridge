// 나눠 읽고 쓰는 JSON. 나누는 크기를 작게 주어 본다. 기대값은 웹 엔진의 JSON이다.
import { expect, it } from 'vitest';
import { parseJson, writeJson } from './json';

const VALUE = {
  cells: [
    { source: ['a "b" \\', 'c\\n{[', '가😀\u0001/'], outputs: [], metadata: {} },
    { data: { 'image/png': 'iVBOR'.repeat(30), n: -1.5e3, t: true, z: null }, empty: '' },
  ],
  escaped: '\\"\n\u2028'.repeat(20),
  metadata: { __proto__x: 1 },
};
/** 이스케이프와 문자의 가운데에도 경계가 오게 나눈다. */
const cut = (s: string, size: number) => Array.from({ length: Math.ceil(s.length / size) }, (_, i) => s.slice(i * size, (i + 1) * size));

// 잡는 결함: 1GB가 넘는 노트북이 화면을 죽이거나 열리지 않는다. 나눈 자리에 걸린 이스케이프 · 이모지가 깨진다. 쓴 글이 Jupyter의 모양과 달라
// 고치지 않은 셀까지 바뀐 것으로 나온다.
it('reads and writes the same as the engine whatever the pieces are', () => {
  const pretty = JSON.stringify(VALUE, null, 1);
  const escaped = pretty.replace(/[^\x20-\x7e\n]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, '0')}`);
  for (const size of [1, 7, 64]) {
    for (const text of [pretty, JSON.stringify(VALUE), escaped]) expect(parseJson(cut(text, size), 10)).toEqual(VALUE);
    expect([...writeJson(VALUE, 0, size)].join('')).toBe(pretty);
  }
  const own = '{"a":[1,2,3,4,5,6],"__proto__":{"x":1}}';
  expect(Object.keys(parseJson([own], 4) as object)).toEqual(['a', '__proto__']);
});

it('refuses broken text instead of returning part of it', () => {
  for (const text of ['{"a": [1, 2, 3', '{"a" 1234567}', '[1, 2, 3] [4]', '["abcdefgh']) expect(() => parseJson([text], 4)).toThrow(SyntaxError);
});
