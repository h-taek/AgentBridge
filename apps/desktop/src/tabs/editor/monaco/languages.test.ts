// 파일 이름으로 고르는 문법 색: JSONL은 줄마다 JSON 색, .plist는 XML 색, CSV·TSV는 열마다 색을 돌려 쓴다.
import { describe, expect, it } from 'vitest';
import { splitColumns } from './languages';
import { applyLanguage, createModel, monaco } from './setup';
import { wrapsLines } from './wrap';

/** 글자마다의 색. 줄바꿈은 뺀다. */
async function colorsOf(path: string, text: string): Promise<(part: string, nth?: number) => string> {
  const model = createModel([text]);
  await applyLanguage(monaco, model, path);
  const el = document.createElement('div');
  el.innerHTML = await monaco.editor.colorize(text, model.getLanguageId(), {});
  model.dispose();
  const spans = [...el.querySelectorAll('span span')].map((s) => [s.textContent!.replaceAll('\u00a0', ' '), s.className] as const);
  return (part, nth = 0) => {
    const hit = spans.filter(([t]) => t.includes(part))[nth];
    if (!hit) throw new Error(`no '${part}' in ${JSON.stringify(spans)}`);
    return hit[1];
  };
}

describe('colors by file name', () => {
  // 잡는 결함: 문법이 이어지지 않아 파일이 한 색으로 보인다. 경우: VS Code 문법(둘째 줄까지), 다른 확장자로 잇는 문법, 우리가 만든 문법.
  it.each([
    ['log.jsonl', '{"a":1}\n{"name":"x"}', 'name', '"x"'],
    ['Info.plist', '<plist><dict>text</dict></plist>', 'dict', 'text'],
    ['.gitignore', '# note\ndist', '# note', 'dist'],
    ['a.webidl', 'interface A {}; // note', 'interface', '// note'],
  ])('colors %s', async (path, text, one, other) => {
    const color = await colorsOf(path, text);
    expect(color(one)).not.toBe(color(other));
  });

  // 잡는 결함: 열 색이 한 색으로 통일되거나, 열이 색 개수(여섯)를 넘으면 색이 없어지거나, 다음 줄에서 번호가 안 돌아온다.
  it('cycles the column colors and starts again on each row', async () => {
    const color = await colorsOf('wide.csv', 'c1,c2,c3,c4,c5,c6,c7\nd1,d2');
    expect(new Set(['c1', 'c2', 'c3', 'c4', 'c5', 'c6'].map((c) => color(c))).size).toBe(6);
    expect([color('c7'), color('d1'), color('d2')]).toEqual([color('c1'), color('c1'), color('c2')]);
  });
});

describe('columns of a delimited line', () => {
  const cells = (line: string, delim: string, quotes: boolean, open?: number) => {
    const { parts, open: next } = splitColumns(line, delim, quotes, open);
    return [parts.flatMap(([from, col], i) => (col < 0 ? [] : [[line.slice(from, parts[i + 1]?.[0]), col]])), next];
  };

  // 잡는 결함: 따옴표 칸 안의 쉼표나 겹친 따옴표에서 칸이 쪼개지고, 여러 줄에 걸친 칸의 다음 줄이 열 번호를 처음부터 다시 센다.
  it('keeps a quoted cell in one column, over lines too', () => {
    expect(cells('a,1,"x,""y"', ',', true)).toEqual([[['a', 0], ['1', 1], ['"x,""y"', 2]], -1]);
    expect(cells('x,"line1', ',', true)).toEqual([[['x', 0], ['"line1', 1]], 1]);
    expect(cells('line2",z', ',', true, 1)).toEqual([[['line2"', 1], ['z', 2]], -1]);
  });

  // 잡는 결함: TSV에서 쉼표로도 열이 나뉘거나, 따옴표로 시작하는 칸이 다음 줄까지 이어진다.
  it('splits TSV on tabs only', () => {
    expect(cells('a\tb,c\t"d', '\t', false)).toEqual([[['a', 0], ['b,c', 1], ['"d', 2]], -1]);
  });
});

describe('line wrapping by file kind', () => {
  // 잡는 결함: 열이나 중괄호 짝이 중요한 구조화 파일이 줄바꿈돼 줄마다 열과 짝이 흐트러진다.
  it.each(['data.csv', 'data.tsv', 'settings.json', 'log.jsonl', 'events.ndjson', 'layout.xml', 'Info.plist'])(
    'keeps %s unwrapped so it scrolls sideways',
    (path) => {
      expect(wrapsLines(path)).toBe(false);
    },
  );

  // 잡는 결함: 줄바꿈을 걸지 않아 긴 문장이 가로로 밀린다.
  it('wraps other files to the editor width', () => {
    expect(wrapsLines('README.md')).toBe(true);
  });
});
