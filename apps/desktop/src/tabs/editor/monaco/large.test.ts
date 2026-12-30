// 큰 문서를 나눠 다루는 일. 나누는 크기를 작게 주어 작은 문서로 본다. 기대값은 나누지 않은 Monaco의 답이다.
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { compareLargeInBackend, handleLargeRanges, replaceEverywhere } from './large';
import { createCompare, monaco } from './setup';

// 백엔드의 답: 첫 줄이 바뀌고, 옛 4줄 뒤에 한 줄이 더해졌다.
vi.mock('../../../panels/files/api', () => ({ fsCompare: async () => '0 1 1 3 0 1 ' }));

const TEXT = Array.from({ length: 40 }, (_, i) => `line ${i} end`).join('\n');
const open = (text = TEXT) => monaco.editor.createModel(text, 'plaintext');
let plain: ReturnType<typeof open>;
let split: ReturnType<typeof open>;
beforeEach(() => {
  [plain, split] = [open(), open()];
  handleLargeRanges(split, 37);
});
afterEach(() => [plain, split].forEach((m) => m.dispose()));

// 잡는 결함: 글자 하나로 꺼낼 수 없는 문서에서 줄바꿈이 든 찾기가 실패하거나, 나눈 자리에 걸친 결과가 빠지거나 두 번 나온다.
it('finds matches over line ends the same way as an unsplit search', () => {
  for (const [search, isRegex] of [['end\nline', false], ['\\d+ end\\nline \\d+ end\\n', true], ['nothing\n', false]] as const) {
    const ranges = (m: typeof plain) => m.findMatches(search, false, isRegex, true, null, false, 999).map((x) => String(x.range));
    expect(ranges(split)).toEqual(ranges(plain));
    for (const lineNumber of [1, 17, 40]) {
      const near = (m: typeof plain) =>
        [m.findNextMatch(search, { lineNumber, column: 3 }, isRegex, true, null, false), m.findPreviousMatch(search, { lineNumber, column: 3 }, isRegex, true, null, false)].map((x) => String(x?.range));
      expect(near(split)).toEqual(near(plain));
    }
  }
});

// 잡는 결함: ⌘A 뒤 지우거나 덮어 치면 큰 문서에서 실패한다. 나눠 고친 것이 한 번에 되돌아오지 않거나 커서가 엉뚱한 곳에 선다.
it('replaces a huge selection and brings it back with one undo', () => {
  const editor = monaco.editor.create(document.createElement('div'), { model: split });
  editor.setSelection(split.getFullModelRange());
  editor.trigger('keyboard', 'type', { text: 'X' });
  expect([split.getValue(), String(editor.getPosition())]).toEqual(['X', '(1,2)']);
  void split.undo();
  expect(split.getValue()).toBe(TEXT);
  editor.dispose();
});

// 잡는 결함: 큰 문서의 모두 바꾸기가 실패하거나, 나눈 자리에서 글이 빠지거나 겹친다. 여러 번 되돌려야 돌아온다.
it('replaces every match, over line ends too, in one undoable step', () => {
  const editor = monaco.editor.create(document.createElement('div'), { model: split });
  for (const [regex, by] of [[/line (\d+)/g, '<$1>'], [/end\nline 1/g, '|']] as const) {
    const search = regex.source;
    replaceEverywhere(
      editor,
      (scope) => split.findMatches(search, scope, true, true, null, true, 999),
      (m) => m.matches![0].replace(new RegExp(search), by),
      37,
    );
    expect(split.getValue()).toBe(TEXT.replace(regex, by));
    void split.undo();
    expect(split.getValue()).toBe(TEXT);
  }
  editor.dispose();
});

// 잡는 결함: Monaco는 50MB가 넘는 글을 견주지 않고 '차이 없음'처럼 보인다. 충돌한 큰 파일의 비교 화면에 바뀐 줄이 나오지 않는다.
it('shows the changed lines of texts Monaco refuses to compare', async () => {
  compareLargeInBackend(10);
  const diff = createCompare(document.createElement('div'), plain, split);
  await vi.waitFor(() => expect(diff.getLineChanges()).toHaveLength(2));
  const lines = diff.getLineChanges()!.map((c) => [c.originalStartLineNumber, c.originalEndLineNumber, c.modifiedStartLineNumber, c.modifiedEndLineNumber]);
  // 끝 번호 0은 그쪽에 줄이 없다는 Monaco의 표시다.
  expect(lines).toEqual([[1, 1, 1, 1], [4, 0, 5, 5]]);
  diff.dispose();
});
