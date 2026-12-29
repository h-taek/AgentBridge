// 확장자별 문법 색 고르기: JSONL은 줄마다 JSON 색, .plist는 XML 색, CSV·TSV는 열마다 색을 돌려 쓴다.
import type { Language } from '@codemirror/language';
import { describe, expect, it } from 'vitest';
import { loadLanguage, wrapsLines } from './cm';

/** 잎 노드(토큰)를 텍스트와 노드 이름 쌍으로 모은다. */
function leaves(lang: Language, text: string): [string, string][] {
  const out: [string, string][] = [];
  lang.parser.parse(text).iterate({
    enter(node) {
      if (node.node.firstChild === null && node.from < node.to) out.push([text.slice(node.from, node.to), node.name]);
    },
  });
  return out;
}

async function languageOf(path: string): Promise<Language> {
  const support = await loadLanguage(path);
  if (!support) throw new Error(`no language for ${path}`);
  return support.language;
}

describe('editor language by extension', () => {
  // 잡는 결함: .jsonl·.ndjson이 언어를 못 얻어 글자가 전부 한 색으로 보이거나, 줄마다 값이 색을 못 받는다.
  // 이미 못 잡는 이유: 기존 시험은 loadLanguage를 부르지 않고, 타입 검사는 실행 결과의 색을 보지 못한다.
  // 기대값 출처: JSON 문법의 노드 이름(PropertyName)은 .json에서 나오는 그대로다. 두 번째 줄의 키가 그 이름을 받아야 한다.
  // 경우: 여러 줄 파일의 둘째 줄 키 한 개(확장자 두 가지 모두).
  it.each(['log.jsonl', 'events.ndjson'])('colors every JSON line in %s, not only the first', async (path) => {
    const lang = await languageOf(path);
    const text = '{"a":1}\n{"name":"x"}\n';
    expect(leaves(lang, text)).toContainEqual(['"name"', 'PropertyName']);
  });

  // 잡는 결함: .plist가 언어 없이 열려 XML 색이 빠진다.
  // 이미 못 잡는 이유: 기존 시험에 .plist 항목이 없고, 확장자 표는 실행 중에 검사되지 않는다.
  // 기대값 출처: XML 문법에서 여는 태그 이름은 TagName 노드다. 'dict'가 그 노드여야 한다.
  // 경우: 여는 태그 한 개. 바이너리 plist는 파일 읽기(NUL 바이트 검사)가 먼저 막으므로 여기서 다루지 않는다.
  it('colors a .plist as XML', async () => {
    const lang = await languageOf('Info.plist');
    const text = '<?xml version="1.0"?>\n<plist><dict><key>k</key></dict></plist>\n';
    expect(leaves(lang, text)).toContainEqual(['dict', 'TagName']);
  });

  // 잡는 결함: 열 색이 한 색으로 통일되거나 구분자 안 따옴표 칸이 두 열로 쪼개져, 열이 눈으로 구분되지 않는다.
  // 이미 못 잡는 이유: 기존에는 CSV 언어가 없어 열을 구분하는 확인이 없다.
  // 기대값 출처: 손으로 센 열 번호. 'a'는 0번, 따옴표로 묶인 "x,y"는 구분자가 안에 있어도 2번 열 하나다.
  // 경우: 한 줄 안에서 열 번호 0·1·2. 따옴표 칸 안의 구분자 한 경우.
  it('gives each CSV column its own color, and a quoted cell with a comma stays one column', async () => {
    const lang = await languageOf('data.csv');
    const cells = leaves(lang, 'a,1,"x,y"\n');
    expect(cells.map(([t]) => t)).toEqual(['a', '1', '"x,y"']);
    const names = cells.map(([, n]) => n);
    expect(new Set(names).size).toBe(3);
  });

  // 잡는 결함: 여러 줄 따옴표 칸의 둘째 줄이 열 번호를 처음부터 다시 세어, 이어진 칸이 다른 열 색을 받는다.
  // 이미 못 잡는 이유: 한 줄짜리 시험은 줄 경계를 넘는 상태를 보지 않는다.
  // 기대값 출처: 이어진 칸은 같은 열 번호다. 같은 줄의 같은 열 칸(첫 줄의 "line1")과 색 이름이 같아야 한다.
  // 경우: 여러 줄 따옴표 칸 하나(열 2), 그 둘째 줄이 같은 열 이름을 받는지.
  it('keeps the column of a quoted cell that continues onto the next line', async () => {
    const lang = await languageOf('data.csv');
    const cells = leaves(lang, 'x,y,"line1\nline2",z\n');
    const first = cells.find(([t]) => t.startsWith('"line1'))!;
    const second = cells.find(([t]) => t.startsWith('line2'))!;
    expect(second[1]).toBe(first[1]);
    expect(cells.find(([t]) => t === 'z')![1]).not.toBe(first[1]);
  });

  // 잡는 결함: 열 번호가 색 개수를 넘을 때 색이 없어지거나(정의되지 않은 색), 줄 바뀔 때 번호가 안 돌아온다.
  // 이미 못 잡는 이유: 위 시험들은 색 개수보다 적은 열만 본다.
  // 기대값 출처: 열 번호를 색 개수로 나눈 나머지가 같으면 같은 색이다. 여덟 번째 열이 첫 열과 같은 색 이름이어야 한다(팔레트 여섯 색).
  // 경우: 여섯 색을 넘는 여덟 열, 다음 줄은 첫 열부터 다시 시작.
  it('cycles CSV colors past the palette length and restarts the count on each row', async () => {
    const lang = await languageOf('wide.csv');
    const row = 'c1,c2,c3,c4,c5,c6,c7,c8\n';
    const cells = leaves(lang, row + row);
    expect(cells).toHaveLength(16);
    const first = cells.slice(0, 8).map(([, n]) => n);
    const second = cells.slice(8, 16).map(([, n]) => n);
    expect(first[6]).toBe(first[0]);
    expect(second).toEqual(first);
  });

  // 잡는 결함: TSV에서 쉼표로도 열이 나뉘어 'b,c' 칸이 둘로 쪼개지거나, 탭 열이 아예 안 나뉜다.
  // 이미 못 잡는 이유: CSV 시험은 쉼표만 쓰므로 구분자 선택을 보지 못한다.
  // 기대값 출처: TSV 정의(탭이 구분자). 탭 사이의 'b,c'는 한 칸이다.
  // 경우: 탭 구분 줄 하나에 쉼표가 든 칸.
  it('splits TSV on tabs only, so a comma inside a cell stays in that cell', async () => {
    const lang = await languageOf('data.tsv');
    const cells = leaves(lang, 'a\tb,c\td\n');
    expect(cells.map(([t]) => t)).toEqual(['a', 'b,c', 'd']);
  });
});

describe('line wrapping by file kind', () => {
  // 잡는 결함: 열이나 중괄호 짝이 중요한 구조화 파일이 줄바꿈돼, 줄마다 열과 짝이 흐트러져 읽히지 않는다.
  // 이미 못 잡는 이유: 기존 시험은 줄바꿈 여부를 보지 않는다. 타입 검사는 확장자 목록의 값을 보지 못한다.
  // 기대값 출처: 사용자 요청(JSONL·XML 같은 구조화 파일은 줄바꿈하지 않고 가로로 스크롤)의 목록.
  // 경우: 요청이 든 구조화 확장자 일곱 가지(CSV·TSV·JSON·JSONL·NDJSON·XML·plist).
  it.each(['data.csv', 'data.tsv', 'settings.json', 'log.jsonl', 'events.ndjson', 'layout.xml', 'Info.plist'])(
    'keeps %s unwrapped so it scrolls sideways',
    (path) => {
      expect(wrapsLines(path)).toBe(false);
    },
  );

  // 잡는 결함: 줄바꿈을 아예 걸지 않거나 구조화 파일 말고는 모두 걸지 않아, 긴 문장이 가로로 밀려 README·CHANGELOG를 읽기 어려운 원래 불편이 남는다.
  // 이미 못 잡는 이유: 기존 편집기 시험은 줄 폭과 줄바꿈을 보지 않는다.
  // 기대값 출처: 사용자 요청(그 밖의 파일은 폭에 맞춰 줄바꿈).
  // 경우: 문서 한 가지(md)와 일반 텍스트 한 가지(txt). 두 확장자는 서로 다른 언어 경로를 타지 않는다.
  it.each(['README.md', 'notes.txt'])('wraps %s to the editor width', (path) => {
    expect(wrapsLines(path)).toBe(true);
  });
});
