import { describe, expect, it } from 'vitest';
import { DiffLayout } from './layout';
import { parseChanges, Rows, type Row, type SideShape } from './rows';

const shape = (lines: number, noEol = false): SideShape => ({ lines, noEol });
const all = (rows: Rows) => Array.from({ length: rows.count }, (_, i) => rows.at(i));
/** `-2`는 뺀 줄 2, `+3`은 더한 줄 3, `4=5`는 양쪽에 있는 줄, `\old`는 줄 끝 표시. */
const line = (l: { kind: string; oldNo?: number; newNo?: number; side?: string } | null): string =>
  l === null ? '·' : l.kind === 'del' ? `-${l.oldNo}` : l.kind === 'add' ? `+${l.newNo}` : l.kind === 'meta' ? `\\${l.side}` : `${l.oldNo}=${l.newNo}`;
const drawn = (r: Row) => (r.kind === 'hunk' ? r.header : r.kind === 'pair' ? `${line(r.left)} ${line(r.right)}` : line(r.line));
const rowsOf = (script: string, old: SideShape, next: SideShape, split = false) => new Rows(parseChanges(script), old, next, split);

describe('diff rows', () => {
  // 잡는 결함: 묶음 머리의 줄 번호가 틀리거나, 문맥이 세 줄이 아니거나, 멀리 떨어진 바뀜이 한 묶음이 되거나 맞닿은 묶음이 나뉜다.
  it('shows three lines around each change and joins hunks that touch', () => {
    // 열두 줄 사이를 둔 바뀜은 두 묶음, 여섯 줄 사이면 한 묶음이다.
    expect(all(rowsOf('4 1 1 12 0 1 ', shape(20), shape(21))).map(drawn)).toEqual([
      '@@ -2,7 +2,7 @@', '2=2', '3=3', '4=4', '-5', '+5', '6=6', '7=7', '8=8',
      '@@ -15,6 +15,7 @@', '15=15', '16=16', '17=17', '+18', '18=19', '19=20', '20=21',
    ]);
    expect(rowsOf('4 1 1 6 1 1 ', shape(20), shape(20)).hunks).toHaveLength(1);
    expect(rowsOf('4 1 1 7 1 1 ', shape(20), shape(20)).hunks).toHaveLength(2);
    expect(drawn(rowsOf('0 0 2 ', shape(0), shape(2)).at(0))).toBe('@@ -0,0 +1,2 @@');
    expect(rowsOf('', shape(5), shape(5)).count).toBe(0);
  });

  // 잡는 결함: 나란히 보기에서 뺀 줄과 더한 줄의 짝이 어긋나거나, 남는 쪽이 비지 않는다. 줄 끝 표시가 다른 쪽 칸에 선다.
  it('pairs removed and added lines side by side', () => {
    expect(all(rowsOf('1 2 1 ', shape(4), shape(3), true)).map(drawn)).toEqual(['@@ -1,4 +1,3 @@', '1=1', '-2 +2', '-3 ·', '4=3']);
    expect(all(rowsOf('0 1 1 ', shape(1, true), shape(1), true)).map(drawn)).toEqual(['@@ -1,1 +1,1 @@', '-1 +1', '\\old']);
  });

  // 잡는 결함: 마지막 개행만 다른 변경에서 어느 쪽에 개행이 없는지 보이지 않거나, 바뀌지 않은 마지막 줄에 표시가 두 번 선다.
  it('marks the side that has no newline at the end', () => {
    const last = (script: string, old: SideShape, next: SideShape) => all(rowsOf(script, old, next)).slice(1).map(drawn);
    expect(last('0 1 1 ', shape(1, true), shape(1))).toEqual(['-1', '\\old', '+1']);
    expect(last('0 1 1 ', shape(1, true), shape(1, true))).toEqual(['-1', '\\old', '+1', '\\new']);
    expect(last('0 1 1 ', shape(2, true), shape(2, true))).toEqual(['-1', '+1', '2=2', '\\both']);
  });

  // 잡는 결함: 줄 번호로 되찾은 자리가 어긋나 메모 칸이 다른 줄 아래에 열리거나, 보이지 않는 줄을 고른 것으로 본다.
  it('finds a line again by its number in both views', () => {
    const [old, next] = [shape(24, true), shape(24, true)];
    const script = '0 0 2 5 3 0 9 1 2 ';
    const [rows, split] = [rowsOf(script, old, next), rowsOf(script, old, next, true)];
    all(rows).forEach((r, i) => {
      if (r.kind !== 'line' || r.line.kind === 'meta') return;
      if (r.line.oldNo !== undefined) expect(rows.rowOf('old', r.line.oldNo)).toBe(i);
      if (r.line.newNo !== undefined) expect(rows.rowOf('new', r.line.newNo)).toBe(i);
      const pair = split.at(split.pairRow(r.line)!);
      const sides = pair.kind === 'pair' ? [pair.left, pair.right] : pair.kind === 'line' ? [pair.line] : [];
      expect(sides).toContainEqual(r.line);
    });
    expect(rows.rowOf('old', 13)).toBeNull();
    // 더한 두 줄만큼 밀리고, 뺀 줄은 새 쪽에 없다.
    expect([rows.mate(1), rows.mate(6), rows.mate(9)]).toEqual([3, null, 8]);
  });

  // 잡는 결함: 줄이 많아 보이는 줄만 그릴 때 묶음 머리와 메모 칸의 높이를 빠뜨려 다른 줄이 보인다.
  it('places rows with taller hunk headers and an open note', () => {
    const layout = new DiffLayout(6, [0, 3], 18, { row: 4, height: 100 });
    expect([0, 1, 2, 3, 4, 5, 6].map((i) => layout.topOf(i))).toEqual([0, 24, 42, 60, 84, 202, 220]);
    expect([0, 23, 24, 83, 84, 201, 202, 999].map((y) => layout.at(y))).toEqual([0, 0, 1, 3, 4, 4, 5, 5]);
  });
});
