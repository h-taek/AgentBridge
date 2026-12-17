import { describe, expect, it } from 'vitest';
import { diffLines, hunks, sideBySide, splitLines } from './diff';

const texts = (ops: ReturnType<typeof diffLines>, kinds: string[]) => ops.filter((o) => kinds.includes(o.kind)).map((o) => o.text);

describe('diff.splitLines', () => {
  it('끝 개행은 줄을 늘리지 않고, 빈 글은 줄이 없다', () => {
    expect(splitLines('a\nb\n')).toEqual(['a', 'b']);
    expect(splitLines('a\nb')).toEqual(['a', 'b']);
    expect(splitLines('')).toEqual([]);
    expect(splitLines(null)).toEqual([]);
  });
});

describe('diff.diffLines', () => {
  it('같은 글이면 모두 바뀌지 않은 줄이다', () => {
    const ops = diffLines('a\nb\n', 'a\nb\n');
    expect(ops.every((o) => o.kind === 'ctx')).toBe(true);
    expect(hunks(ops)).toEqual([]);
  });

  it('한 줄을 바꾸면 옛 쪽 줄 번호와 새 쪽 줄 번호가 각각 붙는다', () => {
    const ops = diffLines('a\nb\nc\n', 'a\nB\nc\n');
    expect(ops.map((o) => [o.kind, o.oldNo, o.newNo, o.text])).toEqual([
      ['ctx', 1, 1, 'a'],
      ['del', 2, undefined, 'b'],
      ['add', undefined, 2, 'B'],
      ['ctx', 3, 3, 'c'],
    ]);
  });

  it('옛 글이 없으면(새 파일) 모든 줄이 추가다', () => {
    const ops = diffLines('', 'x\ny\n');
    expect(ops.map((o) => [o.kind, o.newNo])).toEqual([
      ['add', 1],
      ['add', 2],
    ]);
  });

  it('새 글이 없으면(지운 파일) 모든 줄이 삭제다', () => {
    const ops = diffLines('x\ny\n', '');
    expect(ops.map((o) => [o.kind, o.oldNo])).toEqual([
      ['del', 1],
      ['del', 2],
    ]);
  });

  it('옛 쪽과 새 쪽의 줄 순서를 그대로 지킨다(앞뒤가 섞인 바뀜)', () => {
    const old = 'p\nq\nr\ns\nt\n';
    const next = 'r\np\nq\nx\nt\n';
    const ops = diffLines(old, next);
    expect(texts(ops, ['ctx', 'del'])).toEqual(splitLines(old));
    expect(texts(ops, ['ctx', 'add'])).toEqual(splitLines(next));
  });

  it('줄이 아주 많아 표를 만들 수 없어도 줄을 빠뜨리지 않는다', () => {
    const old = Array.from({ length: 2500 }, (_, i) => `o${i}`).join('\n');
    const next = Array.from({ length: 2500 }, (_, i) => `n${i}`).join('\n');
    const ops = diffLines(old, next);
    expect(texts(ops, ['ctx', 'del'])).toEqual(splitLines(old));
    expect(texts(ops, ['ctx', 'add'])).toEqual(splitLines(next));
  });
});

describe('diff.hunks', () => {
  it('바뀐 줄 앞뒤 세 줄씩을 묶고 @@ 머리를 단다', () => {
    const lines = Array.from({ length: 10 }, (_, i) => `l${i + 1}`);
    const old = lines.join('\n');
    const next = lines.map((l, i) => (i === 4 ? 'CHANGED' : l)).join('\n');
    const hs = hunks(diffLines(old, next));
    expect(hs).toHaveLength(1);
    expect(hs[0].header).toBe('@@ -2,7 +2,7 @@');
    expect(hs[0].lines.map((o) => o.text)).toEqual(['l2', 'l3', 'l4', 'l5', 'CHANGED', 'l6', 'l7', 'l8']);
    expect(hs[0].lines.filter((o) => o.kind !== 'ctx').map((o) => o.kind)).toEqual(['del', 'add']);
  });

  it('멀리 떨어진 두 바뀜은 두 묶음이다', () => {
    const lines = Array.from({ length: 30 }, (_, i) => `l${i + 1}`);
    const next = lines.map((l, i) => (i === 2 || i === 25 ? 'X' : l)).join('\n');
    expect(hunks(diffLines(lines.join('\n'), next))).toHaveLength(2);
  });
});

describe('diff.sideBySide', () => {
  it('삭제 묶음과 추가 묶음을 줄 순서대로 짝짓고 남는 쪽은 비운다', () => {
    const [h] = hunks(diffLines('a\nx\ny\nb\n', 'a\nz\nb\n'));
    const pairs = sideBySide(h.lines);
    const del = pairs.filter((p) => p.left?.kind === 'del');
    expect(del.map((p) => p.left?.text)).toEqual(['x', 'y']);
    expect(pairs.find((p) => p.left?.text === 'y')?.right).toBeNull();
    expect(pairs.find((p) => p.left?.text === 'x')?.right?.text).toBe('z');
  });
});

describe('diff.줄 끝 차이', () => {
  it('마지막 개행만 다르면 바뀐 것이다(git처럼 옛 쪽 줄 끝 표시를 단다)', () => {
    const hs = hunks(diffLines('a', 'a\n'));
    expect(hs).toHaveLength(1);
    expect(hs[0].lines.map((o) => [o.kind, o.text])).toEqual([
      ['del', 'a'],
      ['meta', '\\ No newline at end of file'],
      ['add', 'a'],
    ]);
  });

  it('줄 끝만 CRLF로 바뀌면 바뀐 것이다. 화면 글에는 CR을 싣지 않는다', () => {
    const hs = hunks(diffLines('a\r\n', 'a\n'));
    expect(hs).toHaveLength(1);
    expect(hs[0].lines.filter((o) => o.kind !== 'meta').map((o) => o.text)).toEqual(['a', 'a']);
  });

  it('양쪽 모두 마지막 개행이 없고 글이 같으면 바뀐 곳이 없다', () => {
    expect(hunks(diffLines('a', 'a'))).toEqual([]);
  });

  it('나란히 보기에서 줄 끝 표시는 그 쪽 칸에만 선다', () => {
    const [h] = hunks(diffLines('a', 'a\n'));
    const pairs = sideBySide(h.lines);
    expect(pairs.find((p) => p.left?.kind === 'meta')?.right).toBeNull();
    expect(pairs.find((p) => p.right?.kind === 'add')?.left?.kind).toBe('del');
  });
});

