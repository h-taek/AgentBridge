// CodeMirror 6 구성: Dark Modern 모양(목업 10 편집기 .eb·.cl), 문법 색, 언어 고르기, 파일 안 찾기, 바깥 내용 넣기.
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands';
import { HighlightStyle, LanguageDescription, LanguageSupport, StreamLanguage, syntaxHighlighting } from '@codemirror/language';
import { languages } from '@codemirror/language-data';
import { highlightSelectionMatches, search, searchKeymap } from '@codemirror/search';
import { Annotation, Compartment, type Extension } from '@codemirror/state';
import {
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  keymap,
  lineNumbers,
} from '@codemirror/view';
import { Tag, tags } from '@lezer/highlight';
import { findPanel } from './FindPanel';

/** 바깥 내용을 넣은 거래. 사용자 수정이 아니므로 자동 저장을 걸지 않는다. */
export const external = Annotation.define<boolean>();

const MONO = 'var(--mono-font)';

// CSV·TSV 열 색(Rainbow CSV처럼 열 번호를 돌려 쓴다). 위 Dark Modern 색 가운데 여섯 개를 고르고, 이웃한 열이 겹치지 않게 순서를 맞춘다.
const COLUMN_COLORS = ['#569cd6', '#ce9178', '#c586c0', '#b5cea8', '#dcdcaa', '#d16969'];
const COLUMN_TAGS = COLUMN_COLORS.map(() => Tag.define());

// 목업 10 .eb .k/.ty/.fn/.va/.cm/.st/.nu 색(VS Code Dark Modern). 목업에 없는 갈래는 Dark Modern 토큰 색을 따른다.
const darkModern = HighlightStyle.define([
  ...COLUMN_TAGS.map((tag, i) => ({ tag, color: COLUMN_COLORS[i] })),
  { tag: [tags.keyword, tags.modifier, tags.operatorKeyword, tags.definitionKeyword, tags.moduleKeyword, tags.self, tags.null, tags.bool, tags.atom], color: '#569cd6' },
  { tag: tags.controlKeyword, color: '#c586c0' },
  { tag: [tags.typeName, tags.className, tags.namespace, tags.standard(tags.typeName)], color: '#4ec9b0' },
  { tag: [tags.function(tags.variableName), tags.function(tags.propertyName), tags.macroName], color: '#dcdcaa' },
  { tag: [tags.variableName, tags.propertyName, tags.attributeName, tags.labelName], color: '#9cdcfe' },
  { tag: [tags.comment, tags.lineComment, tags.blockComment, tags.docComment], color: '#6a9955' },
  { tag: [tags.string, tags.special(tags.string), tags.character], color: '#ce9178' },
  { tag: [tags.number, tags.unit], color: '#b5cea8' },
  { tag: tags.regexp, color: '#d16969' },
  { tag: tags.escape, color: '#d7ba7d' },
  { tag: [tags.tagName, tags.angleBracket], color: '#569cd6' },
  { tag: tags.heading, color: '#569cd6', fontWeight: 'bold' },
  { tag: tags.strong, fontWeight: 'bold' },
  { tag: tags.emphasis, fontStyle: 'italic' },
  { tag: tags.link, color: '#3794ff', textDecoration: 'underline' },
  { tag: tags.invalid, color: '#f44747' },
  { tag: [tags.operator, tags.punctuation, tags.bracket], color: '#d4d4d4' },
  { tag: tags.meta, color: '#569cd6' },
]);

const theme = EditorView.theme(
  {
    // 글자 크기·줄 높이는 앱 설정(--editor-*)이다. 바뀌면 편집기 탭이 다시 잰다(Body.tsx).
    '&': { height: '100%', backgroundColor: 'transparent', color: 'var(--fg)', fontSize: 'var(--editor-font-size)' },
    '&.cm-focused': { outline: 'none' },
    '.cm-scroller': { fontFamily: MONO, lineHeight: 'var(--editor-line-height)' },
    '.cm-content': {
      padding: '6px 0 20px',
      fontFamily: MONO,
      fontSize: 'var(--editor-font-size)',
      lineHeight: 'var(--editor-line-height)',
      caretColor: '#aeafad',
    },
    // 줄 번호 구분선과 글 사이 틈.
    '.cm-line': { padding: '0 4px 0 12px' },
    '.cm-cursor, .cm-dropCursor': { borderLeftColor: '#aeafad' },
    '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, ::selection': {
      backgroundColor: '#264f78',
    },
    '.cm-activeLine': { backgroundColor: 'rgba(255,255,255,.04)' },
    '.cm-selectionMatch': { backgroundColor: 'rgba(173,214,255,.15)' },
    // 줄 번호 칸은 가로로 밀어도 제자리에 남으므로 바탕을 카드 바탕(창 바탕 위 --stagebg)과 같게 칠해 밑으로 지나가는 글자를 가린다.
    '.cm-gutters': { backgroundColor: 'rgba(22,22,22,.95)', border: 'none', borderRight: '1px solid rgba(255,255,255,.1)', color: '#6e7681' },
    '.cm-lineNumbers': { paddingRight: '18px' },
    '.cm-lineNumbers .cm-gutterElement': { minWidth: '34px', padding: '0', textAlign: 'right' },
    '.cm-activeLineGutter': { backgroundColor: 'rgba(31,31,31,.96)', color: 'var(--fg)' },
    '.cm-searchMatch': { backgroundColor: 'rgba(234,92,0,.33)' },
    '.cm-searchMatch.cm-searchMatch-selected': { backgroundColor: 'rgba(81,92,106,.8)' },
    // 아래 창(줄 이동, ⌘⌥G). 찾기 창의 모양은 FindPanel.tsx · find.css다.
    '.cm-panels': { backgroundColor: '#202020', color: 'var(--fg)' },
    '.cm-textfield': { backgroundColor: '#313131', border: '1px solid #3c3c3c', borderRadius: '4px', color: 'var(--fg)' },
    '.cm-textfield:focus': { outline: '1px solid rgba(255,255,255,.55)', outlineOffset: '-1px' },
    '.cm-button': { backgroundImage: 'none', backgroundColor: 'transparent', border: '1px solid #3c3c3c', borderRadius: '4px', color: 'var(--fg)' },
    '.cm-button:hover': { backgroundColor: 'rgba(255,255,255,.06)' },
  },
  { dark: true },
);

// 찾기 창의 자리. 편집기는 글 위 오른쪽에 띄운다(가린 줄은 결과로 갈 때 CodeMirror가 그 아래로 스크롤한다).
const floatingFind = EditorView.theme({
  '.cm-panels.cm-panels-top': { position: 'absolute', top: '8px', left: 'auto', right: '14px', maxWidth: 'calc(100% - 28px)', backgroundColor: 'transparent' },
});

// 노트북 셀은 낮아서 띄우면 다른 셀을 덮는다. 셀 안 위쪽 오른쪽에 자리를 차지한다.
const inlineFind = EditorView.theme({
  '.cm-panels.cm-panels-top': { display: 'flex', justifyContent: 'flex-end', padding: '0 8px 6px', backgroundColor: 'transparent' },
});

/** 편집기·비교 화면이 함께 쓰는 모양. */
export function look(): Extension {
  return [
    theme,
    floatingFind,
    syntaxHighlighting(darkModern),
    lineNumbers(),
    highlightActiveLine(),
    highlightActiveLineGutter(),
    drawSelection(),
    EditorView.contentAttributes.of({ 'data-probe': 'tab.editor.body' }),
  ];
}

/** 노트북 셀 편집기의 생김새: 줄 번호 · 현재 줄 칠하기 없이 글자색과 선택만(VS Code 노트북 셀). */
export function cellLook(): Extension {
  return [theme, inlineFind, syntaxHighlighting(darkModern), drawSelection()];
}

/** 고치는 편집기(⌘S는 바깥에서 준다). */
export function editing(onSave: () => void): Extension {
  return [
    history(),
    highlightSelectionMatches(),
    search({ top: true, createPanel: findPanel }),
    keymap.of([
      { key: 'Mod-s', run: () => (onSave(), true), preventDefault: true },
      ...searchKeymap,
      ...historyKeymap,
      ...defaultKeymap,
      indentWithTab,
    ]),
  ];
}

// .gitignore 같은 무시 목록(VS Code 'Ignore' 언어): # 주석과 줄 앞 ! 부정만 색을 넣는다.
const ignoreLanguage = StreamLanguage.define<null>({
  name: 'ignore',
  token(stream) {
    if (stream.sol()) {
      if (stream.match(/^\s*#.*/)) return 'comment';
      if (stream.eat('!')) return 'keyword';
    }
    stream.skipToEnd();
    return null;
  },
});

// CSV·TSV: 구분자로 열을 나누고 열마다 색을 준다. 따옴표(quotes) 칸 안의 구분자와 줄바꿈은 같은 열이고, 여러 줄에 걸친 칸도 줄을 넘어 열 번호를 이어 간다.
type DelimitedState = { col: number; start: boolean; quoted: boolean };

function delimitedLanguage(delim: string, quotes: boolean) {
  return StreamLanguage.define<DelimitedState>({
    name: quotes ? 'csv' : 'tsv',
    tokenTable: Object.fromEntries(COLUMN_TAGS.map((tag, i) => [`col${i}`, tag])),
    startState: () => ({ col: 0, start: true, quoted: false }),
    copyState: (s) => ({ ...s }),
    token(stream, state) {
      if (stream.sol() && !state.quoted) {
        state.col = 0;
        state.start = true;
      }
      if (!state.quoted && stream.eat(delim)) {
        state.col++;
        state.start = true;
        return null;
      }
      const color = `col${state.col % COLUMN_COLORS.length}`;
      if (state.quoted || (quotes && state.start && stream.eat('"'))) {
        state.start = false;
        state.quoted = true;
        // 닫는 따옴표까지 읽는다. 두 번 겹친 따옴표("")는 글자다.
        while (!stream.eol()) {
          if (stream.next() === '"') {
            if (stream.eat('"')) continue;
            state.quoted = false;
            break;
          }
        }
        return color;
      }
      state.start = false;
      stream.eatWhile((c) => c !== delim);
      return color;
    },
  });
}

const CSV_LANGUAGE = new LanguageSupport(delimitedLanguage(',', true));
const TSV_LANGUAGE = new LanguageSupport(delimitedLanguage('\t', false));

// 확장자로는 못 고르는 파일 이름을 VS Code가 붙이는 언어로 잇는다(이름은 language-data의 언어 이름).
const NAME_LANGUAGES: [RegExp, string][] = [
  [/^\.(editorconfig|npmrc|yarnrc|gitattributes|gitconfig|gitmodules)$|^\.env(\..+)?$|\.(conf|cfg)$/, 'Properties files'],
  [/^\.(zshrc|zshenv|zprofile|bashrc|bash_profile|profile)$/, 'Shell'],
  [/^Cargo\.lock$/, 'TOML'],
  [/\.(jsonc|jsonl|ndjson|code-workspace)$|^\.(prettierrc|eslintrc|babelrc|swcrc)$/, 'JSON'],
  [/\.plist$/, 'XML'],
];

/** 파일 이름으로 언어를 고른다. 모르는 확장자면 null. */
export function loadLanguage(path: string): Promise<LanguageSupport | null> {
  const name = path.slice(path.lastIndexOf('/') + 1);
  if (/^\.[\w.-]*ignore$/.test(name)) return Promise.resolve(new LanguageSupport(ignoreLanguage));
  if (/\.csv$/.test(name)) return Promise.resolve(CSV_LANGUAGE);
  if (/\.tsv$/.test(name)) return Promise.resolve(TSV_LANGUAGE);
  const alias = NAME_LANGUAGES.find(([re]) => re.test(name))?.[1];
  const desc = alias ? LanguageDescription.matchLanguageName(languages, alias, false) : LanguageDescription.matchFilename(languages, name);
  return desc ? desc.load().catch(() => null) : Promise.resolve(null);
}

// 구조화 파일은 줄바꿈하면 열·중괄호 짝이 줄마다 흩어지므로 가로로 스크롤한다(CSV·TSV·JSON·JSONL·NDJSON·XML·plist).
const STRUCTURED = /\.(csv|tsv|jsonc?|jsonl|ndjson|xml|plist|code-workspace)$|^\.(prettierrc|eslintrc|babelrc|swcrc)$/;

/** 이 파일의 긴 줄을 편집기 폭에 맞춰 줄바꿈하는가. 구조화 파일만 아니면 줄바꿈한다. */
export function wrapsLines(path: string): boolean {
  return !STRUCTURED.test(path.slice(path.lastIndexOf('/') + 1));
}

/** 줄바꿈 설정 칸. 같은 탭에서 파일 종류가 바뀌면 Body가 이 칸을 다시 채운다. */
export const lineWrap = new Compartment();

export function lineWrapFor(path: string): Extension {
  return wrapsLines(path) ? EditorView.lineWrapping : [];
}

/** 바뀐 부분만 바꿔 넣는다(앞뒤 같은 부분은 그대로 두어 커서·스크롤이 남는다). */
export function replaceText(view: EditorView, text: string, userEdit = false): void {
  const old = view.state.doc.toString();
  if (old === text) return;
  let start = 0;
  const max = Math.min(old.length, text.length);
  while (start < max && old.charCodeAt(start) === text.charCodeAt(start)) start++;
  let endOld = old.length;
  let endNew = text.length;
  while (endOld > start && endNew > start && old.charCodeAt(endOld - 1) === text.charCodeAt(endNew - 1)) {
    endOld--;
    endNew--;
  }
  view.dispatch({
    changes: { from: start, to: endOld, insert: text.slice(start, endNew) },
    annotations: userEdit ? [] : external.of(true),
  });
}
