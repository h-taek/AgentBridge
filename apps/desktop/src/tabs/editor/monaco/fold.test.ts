// JSON 접기가 짝을 찾는 일. 기대값은 들여 쓴 JSON의 모양이다: 묶음을 연 줄과 닫는 줄은 들여쓰기가 같다.
import { expect, it } from 'vitest';
import { closing } from './fold';
import { loadMonaco } from './load';

const { monaco } = await loadMonaco();

// 잡는 결함: 글 안의 괄호나 이스케이프한 따옴표에 속거나, 나눠 읽는 경계에서 줄을 잘못 세어 엉뚱한 곳까지 접힌다. 묶음이 아닌 줄에 꺾쇠가 나온다.
it('folds a group to the line that closes it, whatever its strings hold', () => {
  const one = (i: number) => ({ id: i, note: `] } \\" { [ ${'글'.repeat(i % 50)}`, list: [[i], [], { '}': '//' }], empty: {} });
  const text = JSON.stringify({ first: one(1), items: Array.from({ length: 12_000 }, (_, i) => one(i)), end: [true] }, null, 2);
  expect(text.length).toBeGreaterThan(2 << 20);
  const lines = text.split('\n');
  const model = monaco.editor.createModel(text, 'plaintext');
  const indent = (l: number) => lines[l - 1].search(/\S/);
  const found = (l: number) => {
    const steps = closing(model, l);
    let r = steps.next();
    while (!r.done) r = steps.next();
    return r.value;
  };
  const check = [1, lines.findIndex((l) => l.includes('"items"')) + 1, ...Array.from({ length: 120 }, (_, i) => i + 2)];
  for (const l of check) {
    let want: number | null = null;
    if (/[[{]$/.test(lines[l - 1])) for (want = l + 1; indent(want) !== indent(l); ) want++;
    expect([l, found(l)]).toEqual([l, want]);
  }
  model.dispose();
});
