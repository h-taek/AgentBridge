// 백엔드의 비교 답(src-tauri/src/compare.rs의 `summary`)을 흉내 낸다. 바뀐 자리는 앞뒤로 같은 줄을 뗀 한 군데로만 적는다.
import type { DiffOpened } from '../../panels/git/api';

const linesOf = (text: string) => text.match(/[^\n]*\n|[^\n]+$/g) ?? [];

export function answer(root: string, old: string, next: string, more: Partial<DiffOpened> = {}): DiffOpened {
  const [a, b] = [linesOf(old), linesOf(next)];
  let head = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) head++;
  let tail = 0;
  while (tail < a.length - head && tail < b.length - head && a.at(-1 - tail) === b.at(-1 - tail)) tail++;
  const [dels, adds] = [a.length - tail - head, b.length - tail - head];
  const shown = (lines: string[]) => lines.map((l) => l.replace(/\r?\n$/, ''));
  const shape = (lines: string[]) => ({ lines: lines.length, noEol: lines.length > 0 && !lines.at(-1)!.endsWith('\n') });
  return {
    root,
    stamp: `${old}|${next}`,
    changes: dels + adds > 0 ? `${head} ${dels} ${adds} ` : '',
    old: shape(a),
    new: shape(b),
    texts: { old: [[1, shown(a)]], new: [[1, shown(b)]] },
    ...more,
  };
}
