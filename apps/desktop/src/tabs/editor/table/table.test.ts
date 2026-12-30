// 표의 읽기 · 색인 · 원문 되돌리기 · 찾기. 기대값은 JSON.parse, 손으로 쓴 단순한 CSV 읽기, 손으로 적은 글이다.
import { describe, expect, it } from 'vitest';
import { Items, readLine } from './cells';
import { findIn, replaceIn, type Query } from './match';
import { adding, fieldRaw, jsonRaw, keepReturns, narrow } from './raw';
import { Row } from './row';
import { RowIndex } from './rows';
import { scan, type Format } from './scan';

/** 되풀이해도 같은 난수. */
function random(seed: number) {
  return (n: number) => {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff;
    return (seed >> 8) % n;
  };
}

describe('reading a JSON line', () => {
  // 잡는 결함: 읽을 수 있는 줄을 빨간 줄로 보이거나, 깨진 줄을 값으로 보인다. 셀의 자리가 어긋나 옆 글자까지 고친다.
  it('agrees with JSON.parse on what is readable and where each value sits', () => {
    const seeds = [
      '{"id": 12345678901234567890, "b":-0.10e+5,"c" : [1, {"x":"]"}, []], "d":{}, "e":"\\u00e9\\n\\"", "f":true,"g":null}',
      ' [1,"a", [2,[3]], {"k":[{}]}] ',
      '"just text"',
      '-0',
      '{"a":{"b":{"c":[[["deep"]]]}}}',
    ];
    const pick = random(7);
    const items = new Items();
    const junk = '{}[]",:\\ 0-.eEtfnu\t';
    for (let n = 0; n < 6000; n++) {
      let s = seeds[n % seeds.length];
      // 한 글자를 지우거나 바꾸거나 더한다.
      if (n >= seeds.length) {
        const at = pick(s.length);
        const c = junk[pick(junk.length)];
        s = [s.slice(0, at) + s.slice(at + 1), s.slice(0, at) + c + s.slice(at + 1), s.slice(0, at) + c + s.slice(at)][n % 3];
      }
      let want: unknown;
      let ok = true;
      try {
        want = JSON.parse(s);
      } catch {
        ok = false;
      }
      expect([s, readLine(s, 0, items) > 0]).toEqual([s, ok]);
      if (!ok) continue;
      const values = Array.from({ length: items.count }, (_, i) => JSON.parse(s.slice(items.from[i], items.to[i])) as unknown);
      if (typeof want !== 'object' || want === null) expect(values).toEqual([want]);
      else if (Array.isArray(want)) expect(values).toEqual(want);
      else expect(Object.fromEntries(values.map((v, i) => [JSON.parse(s.slice(items.nameFrom[i], items.nameTo[i])) as string, v]))).toEqual(want);
    }
  });
});

/** 기준이 되는 CSV 읽기: 글자마다 본다. 닫히지 않은 따옴표가 있으면 그 따옴표가 있는 줄까지를 한 행(null)으로 두고 다음 줄부터 읽는다. */
function plainRows(text: string): { line: number; cells: string[] | null }[] {
  const rows: { line: number; cells: string[] | null }[] = [];
  let [p, line] = [0, 1];
  while (p < text.length) {
    const first = line;
    let opened = p;
    const cells: string[] = [''];
    let quoted = false;
    let atStart = true;
    for (; p < text.length; p++) {
      const c = text[p];
      if (quoted) {
        if (c === '\n') line++;
        if (c !== '"') cells[cells.length - 1] += c;
        else if (text[p + 1] === '"') cells[cells.length - 1] += text[p++];
        else quoted = false;
      } else if (c === '"' && atStart) [quoted, opened] = [true, p];
      else if (c === ',') {
        cells.push('');
        atStart = true;
        continue;
      } else if (c === '\n') break;
      else cells[cells.length - 1] += c;
      atStart = false;
    }
    if (quoted) {
      rows.push({ line: first, cells: null });
      const end = text.indexOf('\n', opened);
      p = end < 0 ? text.length : end + 1;
      line = text.slice(0, p).split('\n').length;
      continue;
    }
    rows.push({ line: first, cells });
    p++;
    line++;
  }
  return rows;
}

/** 글 하나를 문서로 보는 색인. 일꾼 대신 다음 차례에 훑는다. */
function indexed(format: Format, text: string, size = 60) {
  let lines = text.split('\n');
  const index = new RowIndex(
    format,
    {
      count: () => lines.length,
      text: (a, b) => lines.slice(a - 1, b).join('\n'),
      reach: (from, to, n) => {
        let [at, sum] = [from, lines[from - 1].length];
        while (at < to && sum < Math.min(n, 200)) sum += lines[at++].length + 1;
        return at;
      },
    },
    async (t, o) => scan(format, t, { ...o, size }),
    (t, o) => scan(format, t, { ...o, size }),
    () => {},
  );
  index.reset();
  const settle = async () => {
    for (let i = 0; i < 400 && !index.complete; i++) await Promise.resolve();
    for (let i = 0; i < 400; i++) await Promise.resolve();
  };
  return {
    index,
    settle,
    text: () => lines.join('\n'),
    /** `at`부터 `cut`글자를 `put`으로 바꾼다. */
    edit(at: number, cut: number, put: string) {
      const old = lines.join('\n');
      const start = old.slice(0, at).split('\n').length;
      const end = start + old.slice(at, at + cut).split('\n').length - 1;
      lines = (old.slice(0, at) + put + old.slice(at + cut)).split('\n');
      index.edit([{ start, end, added: put.split('\n').length - 1 }], `${old.slice(at, at + cut)}${put}`.includes('"'));
    },
  };
}

describe('row index', () => {
  // 잡는 결함: 칸 안의 줄바꿈, 덩이 경계, 닫히지 않은 따옴표, 고친 뒤의 이어 훑기에서 행의 줄 번호와 수가 어긋나 다른 행을 보이거나 고친다.
  it('finds the same CSV rows as a character-by-character reading, also after edits', async () => {
    const pick = random(11);
    const bits = ['a', '12', ',', ',', '\n', '\n', '"', '""', '"x\ny"', '"p,q"', 'long text here', ''];
    const some = (n: number) => Array.from({ length: n }, () => bits[pick(bits.length)]).join('');
    for (let round = 0; round < 60; round++) {
      const doc = indexed('csv', some(20 + pick(150)));
      for (let step = 0; step < 6; step++) {
        await doc.settle();
        const text = doc.text();
        const want = plainRows(text);
        const { index } = doc;
        expect(index.complete).toBe(true);
        const got = Array.from({ length: index.rows }, (_, i) => index.lineOf(i));
        expect([text, got]).toEqual([text, want.map((r) => r.line)]);
        want.forEach(({ line, cells }, i) => {
          const end = want[i + 1] ? want[i + 1].line - 1 : text.split('\n').length - (i === index.rows - 1 && text.endsWith('\n') ? 1 : 0);
          for (let l = line; l <= end; l++) expect(index.rowAt(l)).toBe(i);
          const row = new Row('csv', line, text.split('\n').slice(line - 1, index.endOf(i)).join('\n'), index.brokenFrom(line)?.from === 0);
          if (cells) expect(cells.map((_, c) => row.value(c))).toEqual(cells);
          else expect(row.bad).toBe(true);
        });
        expect(index.columns().bad).toBe(want.filter((r) => !r.cells).length);
        const at = pick(text.length + 1);
        doc.edit(at, pick(12), some(pick(6)));
      }
    }
  });

  // 잡는 결함: 뒤쪽 줄에만 있는 이름의 열이 빠지거나 순서가 바뀌고, 고쳐서 없어진 열과 고친 깨진 줄이 남는다.
  it('adds JSONL columns in order of appearance and follows edits', async () => {
    const rows = Array.from({ length: 40 }, (_, i) => `{"id":${i},"role":"u"${i === 33 ? ',"error":"late"' : ''}}`);
    rows[5] = '{"id":5,';
    const doc = indexed('jsonl', `${rows.join('\n')}\n`);
    await doc.settle();
    const seen = () => ({ rows: doc.index.rows, keys: doc.index.columns().columns.map((c) => c.key), bad: doc.index.columns().bad });
    expect(seen()).toEqual({ rows: 40, keys: ['id', 'role', 'error'], bad: 1 });
    const at = doc.text().indexOf(',"error":"late"');
    doc.edit(at, ',"error":"late"'.length, '');
    doc.edit(doc.text().indexOf('{"id":5,\n') + 7, 1, ',"new":1}');
    await doc.settle();
    expect(seen()).toEqual({ rows: 40, keys: ['id', 'new', 'role'].sort((a, b) => ['id', 'role', 'new'].indexOf(a) - ['id', 'role', 'new'].indexOf(b)), bad: 0 });
  });
});

describe('writing a cell back', () => {
  // 잡는 결함: 셀을 고칠 때 따옴표 방식 · 이스케이프 · 값의 종류 · 수의 표기가 바뀌어 파일의 뜻이나 고치지 않은 글자가 달라진다.
  it.each([
    ['plain stays plain', 'abc', 'abd', 'abd'],
    ['quoted stays quoted', '"abc"', 'abd', '"abd"'],
    ['a comma needs quotes', 'abc', 'a,c', '"a,c"'],
    ['a line break needs quotes', '', 'a\nc', '"a\nc"'],
    ['a quote is doubled', '5', '5" pipe', '"5"" pipe"'],
  ])('CSV: %s', (_, old, value, raw) => expect(fieldRaw(old, value, 'csv')).toBe(raw));

  const [STRING, NUMBER, WORD, OBJECT] = [1, 2, 3, 4];
  it.each([
    ['text keeps the escapes it did not touch', '"\\u00e9\\/a\\tb"', STRING, 'é/a\tc', '"\\u00e9\\/a\\tc"'],
    ['text written as \\u stays so', '"\\ud55c\\uae00"', STRING, '한국', '"\\ud55c\\uad6d"'],
    ['digits typed into text stay text', '"12"', STRING, '123', '"123"'],
    ['a number is kept as typed', '1e-5', NUMBER, '12345678901234567890', '12345678901234567890'],
    ['a number can become text', '1', NUMBER, '1a', '"1a"'],
    ['an emptied number is null', '1', NUMBER, '', 'null'],
    ['a flag flips', 'true', WORD, 'false', 'false'],
    ['a nested value is its source', '{"a":1}', OBJECT, '{"a": 1.50}', '{"a": 1.50}'],
    ['a broken nested value is refused', '{"a":1}', OBJECT, '{"a":', null],
  ])('JSON: %s', (_, old, kind, value, raw) => expect(jsonRaw(old as string, kind as number, value as string)).toBe(raw));

  it('adds a missing value in the style of its line', () => {
    const put = (line: string, name: string, value: string, textOnly = false) => {
      const add = adding(line, name, textOnly)!;
      return line.slice(0, add.at) + add.raw(value) + line.slice(add.at);
    };
    expect(put('{"a": 1, "b": 2}', 'c', '3')).toBe('{"a": 1, "b": 2, "c": 3}');
    expect(put('{"a":1 }', 'c', '3', true)).toBe('{"a":1,"c":"3" }');
    expect(put('{}', 'c', 'x')).toBe('{"c": "x"}');
    expect(put('[1,2]', '4', '5')).toBe('[1,2,null,null,5]');
    expect(put('{"a":1}', 'c', '')).toBe('{"a":1}');
  });

  it('keeps carriage returns that the input box shows as line breaks', () => {
    expect(keepReturns('a\r\nb\rc\nd', 'a\nb\nc!\nd')).toBe('a\r\nb\rc!\nd');
  });

  it('never cuts an emoji in half when narrowing a change', () => {
    expect(narrow('"😀"', '"😁"')).toEqual({ from: 1, to: 3, text: '😁' });
  });
});

describe('finding in cells', () => {
  const q = (search: string, more: Partial<Query> = {}): Query => ({ search, regexp: false, wholeWord: false, caseSensitive: false, ...more });
  const jsonl = ['{"text":"\\ud55c\\uae00 text","n":10}', '{"n":101,"meta":{"text":["한글"]}}', '{"text":'].join('\n');

  // 잡는 결함: JSON의 열 이름이 모두 걸리거나, `\uXXXX`로 적힌 한글을 못 찾거나, 접힌 묶음 안의 글을 빠뜨린다.
  it('looks at values, not at names or escapes', () => {
    const at = (h: ReturnType<typeof findIn>) => [...h.lines].map((l, i) => [l, h.cols[i] < 0 ? -1 : h.keys.length ? h.keys[h.cols[i]] : h.cols[i]]);
    expect(at(findIn('jsonl', jsonl, q('text')))).toEqual([[0, 'text'], [1, 'meta'], [2, -1]]);
    expect(at(findIn('jsonl', jsonl, q('한글')))).toEqual([[0, 'text'], [1, 'meta']]);
    expect(at(findIn('jsonl', jsonl, q('^10$', { regexp: true })))).toEqual([[0, 'n']]);
    expect(at(findIn('csv', 'a,"x ""q""\ny"\nx,Xx', q('x', { wholeWord: true })))).toEqual([[0, 1], [2, 0]]);
  });

  // 잡는 결함: 바꾸기가 셀 밖의 글자를 고치거나, 바꾼 글 때문에 파일이 깨진다.
  it('replaces inside values and leaves every other character', () => {
    const run = (format: Format, text: string, query: Query, by: string) => {
      let out = text;
      for (const { from, to, raw } of replaceIn(format, text, query, by).reverse()) out = out.slice(0, from) + raw + out.slice(to);
      return out;
    };
    expect(run('jsonl', '{"a": "a \\/ a", "n": 1.0, "o": {"a": "a"}}', q('a', { wholeWord: true }), 'b"')).toBe('{"a": "b\\" \\/ b\\"", "n": 1.0, "o": {"a": "a"}}');
    expect(run('csv', 'k,v\nx1,"x2, z"', q('x(\\d)', { regexp: true }), '$1,')).toBe('k,v\n"1,","2,, z"');
  });
});
