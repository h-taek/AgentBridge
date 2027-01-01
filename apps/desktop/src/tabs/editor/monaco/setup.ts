// Monaco를 앱에 맞춰 여는 곳. 편집기 · 비교 화면 · 노트북 셀 · 첨부 보기가 모두 이것을 쓴다. 덩치가 커서 처음 쓸 때 불러온다(load.ts).
// 편집기에 없는 기능(명령 팔레트, 자동 완성, 우클릭 메뉴, 접기, 미니맵 등)은 아예 싣지 않는다 — 아래에서 부르는 기능이 전부다.
import * as monaco from 'monaco-editor/editor/editor.api.js';
import 'monaco-editor/editor/browser/widget/codeEditor/codeEditorWidget.js';
import 'monaco-editor/editor/browser/widget/diffEditor/diffEditor.contribution.js';
import 'monaco-editor/editor/contrib/bracketMatching/browser/bracketMatching.js';
import 'monaco-editor/editor/contrib/caretOperations/browser/transpose.js';
import 'monaco-editor/editor/contrib/clipboard/browser/clipboard.js';
import 'monaco-editor/editor/contrib/comment/browser/comment.js';
import 'monaco-editor/editor/contrib/cursorUndo/browser/cursorUndo.js';
import 'monaco-editor/editor/contrib/dnd/browser/dnd.js';
import 'monaco-editor/editor/contrib/indentation/browser/indentation.js';
import 'monaco-editor/editor/contrib/lineSelection/browser/lineSelection.js';
import 'monaco-editor/editor/contrib/linesOperations/browser/linesOperations.js';
import 'monaco-editor/editor/contrib/multicursor/browser/multicursor.js';
import 'monaco-editor/editor/contrib/smartSelect/browser/smartSelect.js';
import 'monaco-editor/editor/contrib/toggleTabFocusMode/browser/toggleTabFocusMode.js';
import 'monaco-editor/editor/contrib/wordOperations/browser/wordOperations.js';
import { AbstractLineHighlightOverlay } from 'monaco-editor/editor/browser/viewParts/currentLineHighlight/currentLineHighlight.js';
import { PieceTreeTextBufferBuilder } from 'monaco-editor/editor/common/model/pieceTreeTextBuffer/pieceTreeTextBufferBuilder.js';
import EditorWorker from 'monaco-editor/editor/editor.worker.js?worker';
import { matches } from '../../../commands/registry';
import { winOf } from '../../../ui/windows';
import { changeOf, lengthOf, type Text } from '../text';
import { keepFieldWhileTypingHangul } from './hangul';
import { hostOs } from '@ergane/ui/platform';
import { createJsonFolding, type JsonFolding } from './fold';
import { FOREGROUND } from './languages';
import { knowWindows } from './windows';
import { compareLargeInBackend, handleLargeRanges, keepLargeChangesAsText, wrapLargeWhile } from './large';
import './monaco.css';

export { monaco };
export { createFind, revealLine, showTop, type Find } from '../FindPanel';
export { applyLanguage, foldsJson } from './languages';
export { linesChanged } from './changes';
export { Source } from '../table/source';
export { TableView } from '../table/Table';
export type Editor = monaco.editor.IStandaloneCodeEditor;
export type Model = monaco.editor.ITextModel;

if (hostOs === 'macos') keepFieldWhileTypingHangul();
keepLargeChangesAsText();
compareLargeInBackend();
knowWindows();

// 비교 화면의 바뀐 줄 셈만 워커에서 한다.
(self as { MonacoEnvironment?: monaco.Environment }).MonacoEnvironment = { getWorker: () => new EditorWorker() };

// 여러 커서 기능이 Monaco의 찾기를 함께 불러온다. 창은 우리 것(FindPanel.tsx)이라 그 단축키를 모두 뺀다.
monaco.editor.addKeybindingRules(
  [
    'actions.find',
    'actions.findWithSelection',
    'editor.action.nextMatchFindAction',
    'editor.action.previousMatchFindAction',
    'editor.action.nextSelectionMatchFindAction',
    'editor.action.previousSelectionMatchFindAction',
    'editor.action.startFindReplaceAction',
  ].map((command) => ({ keybinding: 0, command: `-${command}` })),
);

// 글을 고른 동안에도 커서가 있는 줄을 칠한다.
AbstractLineHighlightOverlay.prototype._shouldRenderInContent = function () {
  return this._renderLineHighlight === 'all';
};

const CLEAR = '#00000000';
monaco.editor.defineTheme('ergane', {
  base: 'vs-dark',
  inherit: true,
  rules: [],
  colors: {
    'editor.background': CLEAR,
    'editor.foreground': FOREGROUND,
    // 줄 번호 칸과 그 현재 줄의 색은 monaco.css가 칠한다(글 앞 틈까지 한 칸이라 한 색으로 칠할 수 없다).
    'editorGutter.background': CLEAR,
    'editorCursor.foreground': '#aeafad',
    'editor.selectionBackground': '#264f78',
    'editor.inactiveSelectionBackground': '#264f78',
    'editor.selectionHighlightBackground': '#add6ff26',
    'editor.lineHighlightBackground': '#ffffff0a',
    'editor.lineHighlightBorder': CLEAR,
    'editorLineNumber.foreground': '#6e7681',
    'editorLineNumber.activeForeground': FOREGROUND,
    'editor.findMatchBackground': '#515c6acc',
    'editor.findMatchHighlightBackground': '#ea5c0054',
    // 찾은 줄은 현재 줄로 이미 칠했다.
    'editor.rangeHighlightBackground': CLEAR,
    'editor.findMatchBorder': CLEAR,
    'editor.findMatchHighlightBorder': CLEAR,
    'editorOverviewRuler.border': CLEAR,
    'scrollbar.shadow': CLEAR,
    'scrollbarSlider.background': '#ffffff2e',
    'scrollbarSlider.hoverBackground': '#ffffff4d',
    'scrollbarSlider.activeBackground': '#ffffff66',
    // 비교 화면은 diff 탭과 같은 색이다(diff.css .dt-add · .dt-del).
    'diffEditor.insertedLineBackground': '#2ea04329',
    'diffEditor.removedLineBackground': '#f8514924',
    'diffEditor.insertedTextBackground': '#2ea04355',
    'diffEditor.removedTextBackground': '#f8514955',
    'diffEditor.diagonalFill': '#ffffff0d',
    'diffEditor.border': '#ffffff1a',
    'focusBorder': CLEAR,
  },
});
monaco.editor.setTheme('ergane');

// ─── 글꼴(앱 설정) ───

/** 앱 설정의 고정폭 글꼴 · 편집기 글자 크기 · 줄 높이(CSS 변수, screens/settings/appearance.ts). */
function typography(): monaco.editor.IEditorOptions {
  const css = getComputedStyle(document.documentElement);
  const fontSize = parseFloat(css.getPropertyValue('--editor-font-size')) || 12;
  return {
    fontFamily: css.getPropertyValue('--mono-font').trim() || 'monospace',
    fontSize,
    lineHeight: Math.round(fontSize * (parseFloat(css.getPropertyValue('--editor-line-height')) || 1.5)),
  };
}

const LOOK: monaco.editor.IEditorOptions = {
  // 숨은 입력 칸에 커서 앞 낱말만 둔다. 기본값('auto')은 화면 낭독기를 위해 여러 줄을 넣는데, 한글 · 일본어 · 중국어를 조합할 때 WebKit이
  // 그 칸을 스스로 스크롤해 줄이 위아래로 떨린다(microsoft/monaco-editor#4796).
  accessibilitySupport: 'off',
  editContext: false,
  automaticLayout: false,
  fontLigatures: false,
  minimap: { enabled: false },
  scrollBeyondLastLine: false,
  folding: false,
  glyphMargin: false,
  occurrencesHighlight: 'off',
  matchBrackets: 'never',
  bracketPairColorization: { enabled: false },
  // 문서도 같은 값을 따로 보는데, 이 이름으로 줘야 거기 닿는다.
  ...{ 'bracketPairColorization.enabled': false },
  guides: { indentation: false, highlightActiveIndentation: false, bracketPairs: false },
  autoClosingBrackets: 'never',
  autoClosingQuotes: 'never',
  autoSurround: 'never',
  renderControlCharacters: false,
  renderWhitespace: 'none',
  renderLineHighlight: 'all',
  roundedSelection: false,
  cursorWidth: 1,
  unusualLineTerminators: 'off',
  copyWithSyntaxHighlighting: false,
  overviewRulerLanes: 0,
  overviewRulerBorder: false,
  hideCursorInOverviewRuler: true,
  stickyScroll: { enabled: false },
  wrappingIndent: 'none',
  scrollbar: { useShadows: false, verticalScrollbarSize: 10, horizontalScrollbarSize: 10, verticalSliderSize: 7, horizontalSliderSize: 7 },
};

/** 줄 번호 칸: 숫자 자리(34px 이상) + 틈 18px + 구분선 1px + 글 앞 틈 12px. */
const NUMBERS = 34;
const AFTER_NUMBERS = 18 + 1 + 12;

const FILE: monaco.editor.IEditorOptions = {
  ...LOOK,
  padding: { top: 6, bottom: 20 },
  lineNumbersMinChars: 1,
};

const CELL: monaco.editor.IEditorOptions = {
  ...LOOK,
  lineNumbers: 'off',
  lineDecorationsWidth: 12,
  renderLineHighlight: 'none',
  wordWrap: 'on',
  scrollbar: { ...LOOK.scrollbar, vertical: 'hidden', handleMouseWheel: false, alwaysConsumeMouseWheel: false },
};

/**
 * 한 줄에서 이만큼만 그린다(VS Code와 같다). 잘린 끝을 누를 때마다 네 배씩 더 보인다. 가로로 그릴 수 있는 폭에도 끝이 있어, 그보다 긴 줄은
 * 편집기 폭에서 줄바꿈해 끝까지 보이고 고칠 수 있게 한다.
 */
const LINE_LIMIT = 10_000;
const LINE_LIMIT_MAX = 640_000;

/** `reattach`: 문서를 편집기에서 떼었다 다시 붙인다. */
function showMoreOnClick(editor: monaco.editor.ICodeEditor, reattach: () => void): void {
  editor.onMouseDown((e) => {
    const limit = editor.getOption(monaco.editor.EditorOption.stopRenderingLineAfter);
    if (e.target.type !== monaco.editor.MouseTargetType.CONTENT_TEXT || e.target.position.column < limit) return;
    if (limit < LINE_LIMIT_MAX) return editor.updateOptions({ stopRenderingLineAfter: limit * 4 });
    if (editor.getRawOptions().wordWrapOverride2 === 'on') return;
    editor.updateOptions({ wordWrapOverride2: 'on' });
    wrapLargeWhile([editor.getModel()!], reattach);
  });
}

/** 자리(host)의 크기를 따라간다. 감춘 탭은 크기가 0이라 두었다가 다시 보일 때 맞춘다 — 0에 맞추면 긴 글의 줄바꿈을 모두 다시 셈한다. */
export function followSize(host: HTMLElement, layout: (size: monaco.editor.IDimension) => void): () => void {
  const watch = new (winOf(host).ResizeObserver)(() => {
    const { clientWidth: width, clientHeight: height } = host;
    if (width > 0 && height > 0) layout({ width, height });
  });
  watch.observe(host);
  return () => watch.disconnect();
}

/** 앱 설정의 글꼴이 바뀌면 따라간다. */
function followTypography(apply: (options: monaco.editor.IEditorOptions) => void): () => void {
  const on = () => {
    monaco.editor.remeasureFonts();
    apply(typography());
  };
  window.addEventListener('ergane:typography', on);
  return () => window.removeEventListener('ergane:typography', on);
}

/** 줄 번호 칸의 폭을 글꼴 · 줄 수와 상관없이 같은 틈으로 맞춘다. */
function fitGutter(editor: monaco.editor.ICodeEditor): void {
  const fit = () => {
    const width = editor.getLayoutInfo().lineNumbersWidth;
    const spare = Math.max(0, NUMBERS - width);
    editor.getContainerDomNode().style.setProperty('--gutter-shift', `${spare}px`);
    editor.updateOptions({ lineDecorationsWidth: spare + AFTER_NUMBERS });
  };
  fit();
  editor.onDidLayoutChange(fit);
}

export interface CreateOptions {
  model: Model;
  wrap: boolean;
  readOnly?: boolean;
}

/** 파일 편집기(편집기 탭 · 첨부 보기). 다른 창으로 옮긴 편집기는 키를 받지 못한다. 옮기면 같은 문서로 새로 만든다. */
export function createEditor(host: HTMLElement, { model, wrap, readOnly = false }: CreateOptions): Editor & { folding: JsonFolding } {
  const editor = monaco.editor.create(host, {
    ...FILE,
    ...typography(),
    theme: 'ergane',
    model,
    wordWrap: wrap ? 'on' : 'off',
    stopRenderingLineAfter: LINE_LIMIT,
    readOnly,
    domReadOnly: readOnly,
    dimension: { width: host.clientWidth, height: host.clientHeight },
  });
  fitGutter(editor);
  const reattach = () => {
    const seen = editor.saveViewState();
    editor.setModel(null);
    editor.setModel(model);
    editor.restoreViewState(seen);
  };
  showMoreOnClick(editor, reattach);
  const folding = createJsonFolding(editor, (full) => (full ? wrapLargeWhile([model], reattach) : reattach()));
  const off = [followSize(host, (size) => editor.layout(size)), followTypography((o) => editor.updateOptions(o))];
  editor.onDidDispose(() => off.forEach((f) => f()));
  return Object.assign(editor, { folding });
}

/** 셀 편집기의 가장 큰 높이. 편집기는 제 높이만큼의 줄을 모두 그리므로, 이보다 긴 글은 셀 안에서 스크롤한다. */
const CELL_MOST = 20_000;

/** 노트북 셀. 높이는 글에 맞춰 늘고, 휠은 노트북이 받는다. */
export function createCell(host: HTMLElement, model: Model): Editor {
  const editor = monaco.editor.create(host, { ...CELL, ...typography(), theme: 'ergane', model });
  let width = 0;
  const fit = () => {
    const content = editor.getContentHeight();
    const height = Math.min(content, CELL_MOST);
    editor.updateOptions({ scrollbar: { ...CELL.scrollbar, ...(content > height ? { vertical: 'auto', handleMouseWheel: true } : {}) } });
    host.style.height = `${height}px`;
    if (host.clientWidth > 0) editor.layout({ width: (width = host.clientWidth), height });
  };
  fit();
  editor.onDidContentSizeChange((e) => e.contentHeightChanged && fit());
  const off = [followSize(host, (size) => size.width !== width && fit()), followTypography((o) => editor.updateOptions(o))];
  editor.onDidDispose(() => {
    off.forEach((f) => f());
    // 편집기를 걷은 자리가 높이를 그대로 차지하지 않게 한다.
    host.style.height = '';
  });
  return editor;
}

/** 표의 긴 셀을 고치는 칸. 웹 엔진의 입력 칸은 아주 긴 글(2억 자)을 배치하다 화면째 죽는다. 크기는 `host`가 정한다. */
export function createBox(host: HTMLElement, model: Model): Editor {
  const scrollbar = { ...LOOK.scrollbar, horizontal: 'hidden' as const, verticalScrollbarSize: 6, verticalSliderSize: 4 };
  const options = { ...LOOK, lineNumbers: 'off' as const, lineDecorationsWidth: 9, renderLineHighlight: 'none' as const, stopRenderingLineAfter: LINE_LIMIT, scrollbar };
  const editor = monaco.editor.create(host, { ...options, ...typography(), theme: 'ergane', model, dimension: { width: host.clientWidth, height: host.clientHeight } });
  const off = followSize(host, (size) => editor.layout(size));
  editor.onDidDispose(off);
  return editor;
}

const compared = new WeakMap<monaco.editor.IStandaloneDiffEditor, { dispose(): void }>();

/**
 * 비교 화면의 두 문서를 바꾼다. Monaco는 문서를 바로 받으면 비교를 셈하는 모델을 만들고 풀지 않아, 화면을 닫은 뒤에도 글이 바뀔 때마다
 * 버린 문서를 견준다. 그래서 여기서 만들고 바꾸거나 닫을 때 푼다.
 */
export function setCompared(diff: monaco.editor.IStandaloneDiffEditor, models: monaco.editor.IDiffEditorModel | null): void {
  const before = compared.get(diff);
  const next = models && diff.createViewModel(models);
  diff.setModel(next);
  if (next) compared.set(diff, next);
  else compared.delete(diff);
  before?.dispose();
}

/** 비교 화면: 왼쪽은 읽기 전용, 오른쪽은 고칠 수 있다. */
export function createCompare(host: HTMLElement, original: Model, modified: Model): monaco.editor.IStandaloneDiffEditor {
  const diff = monaco.editor.createDiffEditor(host, {
    ...FILE,
    ...typography(),
    theme: 'ergane',
    wordWrap: 'off',
    diffWordWrap: 'off',
    stopRenderingLineAfter: LINE_LIMIT,
    originalEditable: false,
    renderSideBySide: true,
    useInlineViewWhenSpaceIsLimited: false,
    renderOverviewRuler: false,
    renderIndicators: false,
    renderMarginRevertIcon: false,
    renderGutterMenu: false,
    dimension: { width: host.clientWidth, height: host.clientHeight },
  });
  setCompared(diff, { original, modified });
  for (const side of [diff.getOriginalEditor(), diff.getModifiedEditor()]) {
    fitGutter(side);
    showMoreOnClick(side, () => {
      const [models, seen] = [diff.getModel(), diff.saveViewState()];
      setCompared(diff, null);
      setCompared(diff, models);
      diff.restoreViewState(seen);
    });
  }
  const off = [followSize(host, (size) => diff.layout(size)), followTypography((o) => diff.updateOptions(o))];
  // 비교 화면은 닫혀도 onDidDispose를 내지 않는다.
  const dispose = diff.dispose.bind(diff);
  diff.dispose = () => {
    off.forEach((f) => f());
    dispose();
    compared.get(diff)?.dispose();
  };
  return diff;
}

export const lock = (editor: monaco.editor.ICodeEditor): void => editor.updateOptions({ readOnly: true, domReadOnly: true });

/** 편집기에 초점이 있을 때의 단축키. 처리했으면 Monaco와 웹 엔진에 넘기지 않는다. */
export function onKeys(editor: monaco.editor.ICodeEditor, keys: Record<string, () => boolean | void>): void {
  editor.onKeyDown((e) => {
    const key = Object.keys(keys).find((k) => matches(k, e.browserEvent));
    if (!key || keys[key]() === false) return;
    e.preventDefault();
    e.stopPropagation();
  });
}

// ─── 글 ───

let models = 0;

function bufferOf(text: Text): string {
  const builder = new PieceTreeTextBufferBuilder();
  // '있을 수 있다'로 켜 두면 글 전체를 미리 훑지 않고 보이는 줄에서 확인한다. 훑기는 한글이 든 1.4GB에서 화면을 몇 초 멈춘다.
  builder.containsRTL = true;
  builder.containsUnusualLineTerminators = true;
  for (const piece of text) builder.acceptChunk(piece);
  // Monaco의 문서는 글자 하나 말고 조각으로 만든 버퍼도 받는다(형에는 없다).
  return builder.finish() as unknown as string;
}

/** 들여쓰기는 글에서 알아낸다. 알 수 없으면 두 칸이고, 탭은 네 칸으로 보인다. */
function indent(model: Model): void {
  model.detectIndentation(true, 2);
  if (!model.getOptions().insertSpaces) model.updateOptions({ tabSize: 4 });
}

/** 문서를 만든다. 줄 끝은 LF인 글만 받는다(text.ts의 decode). */
export function createModel(text: Text): Model {
  const model = monaco.editor.createModel(bufferOf(text), 'plaintext', monaco.Uri.from({ scheme: 'ergane', path: `/${++models}` }));
  handleLargeRanges(model);
  indent(model);
  return model;
}

export function textOf(model: Model): string[] {
  const snapshot = model.createSnapshot();
  const out: string[] = [];
  for (let piece = snapshot.read(); piece !== null; piece = snapshot.read()) if (piece) out.push(piece);
  return out;
}

/** 이보다 많이 바뀌면 되돌리기 기록에 넣지 않고 문서를 통째로 바꾼다(기록이 옛 글과 새 글을 모두 쥔다). */
const UNDOABLE = 64 * 1024 * 1024;

/** 바뀐 부분만 바꿔 넣는다(커서와 되돌리기가 남는다). `editor`를 주면 보던 줄이 제자리에 남는다. */
export function replaceText(model: Model, next: Text, editor?: monaco.editor.ICodeEditor): void {
  const change = changeOf(textOf(model), next);
  if (!change) return;
  const top = editor?.getVisibleRanges()[0]?.startLineNumber;
  const offset = top === undefined ? 0 : editor!.getScrollTop() - editor!.getTopForLineNumber(top);
  const from = model.getPositionAt(change.start);
  const to = model.getPositionAt(change.end);
  const lines = model.getLineCount();
  if (change.end - change.start + lengthOf(change.insert) > UNDOABLE) {
    const seen = editor?.saveViewState() ?? null;
    model.setValue(bufferOf(next));
    editor?.restoreViewState(seen);
  } else {
    model.pushStackElement();
    model.pushEditOperations([], [{ range: monaco.Range.fromPositions(from, to), text: change.insert.join('') }], () => null);
    model.pushStackElement();
  }
  if (top !== undefined && to.lineNumber < top) {
    editor!.setScrollTop(editor!.getTopForLineNumber(top + model.getLineCount() - lines) + offset, monaco.editor.ScrollType.Immediate);
  }
}
