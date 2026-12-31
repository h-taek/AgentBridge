// Monaco가 형을 내보내지 않는 안쪽 모듈. 쓰는 것만 적는다. 버전을 올릴 때 함께 본다(package.json에 버전을 못 박아 둔다).
declare module 'monaco-editor/editor/common/model/pieceTreeTextBuffer/pieceTreeTextBufferBuilder.js' {
  /** 글을 조각으로 받아 편집기 문서의 버퍼를 만든다. */
  export class PieceTreeTextBufferBuilder {
    /** 오른쪽에서 왼쪽으로 쓰는 글자, 드문 줄바꿈 글자가 있을 수 있는가. 꺼져 있으면 글을 받을 때마다 훑어 정한다. */
    containsRTL: boolean;
    containsUnusualLineTerminators: boolean;
    acceptChunk(chunk: string): void;
    finish(normalizeEOL?: boolean): object;
  }
}

declare module 'monaco-editor/editor/contrib/find/browser/findState.js' {
  import type { IDisposable } from 'monaco-editor/editor/editor.api.js';
  export interface FindQuery {
    searchString: string;
    replaceString: string;
    isRegex: boolean;
    wholeWord: boolean;
    matchCase: boolean;
  }
  export class FindReplaceState implements Readonly<FindQuery> {
    readonly searchString: string;
    readonly replaceString: string;
    readonly isRegex: boolean;
    readonly wholeWord: boolean;
    readonly matchCase: boolean;
    readonly matchesCount: number;
    change(next: Partial<FindQuery>, moveCursor: boolean): void;
    onFindReplaceStateChange(listener: () => void): IDisposable;
    dispose(): void;
  }
}

declare module 'monaco-editor/editor/contrib/find/browser/findModel.js' {
  import type { editor, Range, Selection } from 'monaco-editor/editor/editor.api.js';
  import type { FindReplaceState } from 'monaco-editor/editor/contrib/find/browser/findState.js';
  /** 세는 결과 수의 위. */
  export const MATCHES_LIMIT: number;
  /** 찾기 창 없이 찾기만: 결과를 칠하고 세고, 옮겨 가고, 바꾼다. */
  export class FindModelBoundToEditorModel {
    constructor(editor: editor.ICodeEditor, state: FindReplaceState);
    readonly _decorations: {
      /** 고른 자리와 겹치는 결과의 번호(1부터). 없으면 0이다. */
      getCurrentMatchesPosition(selection: Selection): number;
      getDecorationRangeAt(index: number): Range | null;
    };
    moveToNextMatch(): void;
    moveToPrevMatch(): void;
    replace(): void;
    replaceAll(): void;
    /** 바꿀 글을 만드는 규칙(`$1` 같은 자리 포함). */
    _getReplacePattern(): { hasReplacementPatterns: boolean; buildReplaceString(matches: string[] | null, preserveCase: boolean): string };
    /** 찾는 글의 결과. */
    _findMatches(scopes: Range[] | null, captureMatches: boolean, limit: number): editor.FindMatch[];
    dispose(): void;
  }
}

declare module 'monaco-editor/editor/browser/controller/editContext/textArea/textAreaEditContextInput.js' {
  /** 숨은 입력 칸을 읽고 쓰는 곳. */
  export class TextAreaInput {
    readonly _textArea: { getValue(): string; readonly _actual: HTMLTextAreaElement };
    /** 칸을 커서 앞 글로 맞춘다. */
    writeNativeTextAreaContent(reason: string): void;
  }
}

declare module 'monaco-editor/editor/browser/viewParts/currentLineHighlight/currentLineHighlight.js' {
  /** 현재 줄 칠하기(글 쪽과 줄 번호 칸 쪽이 함께 쓴다). */
  export class AbstractLineHighlightOverlay {
    readonly _renderLineHighlight: string;
    _shouldRenderInContent(): boolean;
  }
}

declare module 'monaco-editor/editor/browser/widget/diffEditor/diffProviderFactoryService.js' {
  import type { editor } from 'monaco-editor/editor/editor.api.js';
  interface DocumentDiff {
    changes: unknown[];
    identical: boolean;
    quitEarly: boolean;
    moves: unknown[];
  }
  /** 비교 화면의 바뀐 줄 셈. */
  export class WorkerBasedDocumentDiffProvider {
    computeDiff(original: editor.ITextModel, modified: editor.ITextModel, options: unknown, token: { isCancellationRequested: boolean }): Promise<DocumentDiff>;
  }
}

declare module 'monaco-editor/editor/common/model/editStack.js' {
  type Stored = ArrayBuffer | { byteLength: number; held: SingleModelEditStackData };
  /** 되돌리기 한 걸음의 내용. */
  export class SingleModelEditStackData {
    readonly changes: { oldText: string; newText: string }[];
    serialize(): Stored;
    static deserialize(source: Stored): SingleModelEditStackData;
  }
}

declare module 'monaco-editor/editor/common/model/textModelSearch.js' {
  /** 정규식이 줄바꿈에 걸칠 수 있는가. */
  export function isMultilineRegexSource(source: string): boolean;
  /** 찾을 글을 정규식으로 바꾼다. 틀린 정규식이거나 빈 글이면 null이다. */
  export class SearchParams {
    constructor(search: string, isRegex: boolean, matchCase: boolean, wordSeparators: string | null);
    parseSearchRequest(): { regex: RegExp; wordSeparators: object | null } | null;
  }
  /** 글 하나에서 차례로 찾는다. */
  export class Searcher {
    constructor(wordSeparators: object | null, regex: RegExp);
    reset(at: number): void;
    next(text: string): RegExpExecArray | null;
  }
}

declare module 'monaco-editor/editor/common/core/wordHelper.js' {
  export const USUAL_WORD_SEPARATORS: string;
}

declare module 'monaco-editor/editor/contrib/find/browser/replacePattern.js' {
  /** 바꿀 글을 만드는 규칙(`$1` 같은 자리 포함). */
  export class ReplacePattern {
    static fromStaticValue(value: string): ReplacePattern;
    buildReplaceString(matches: string[] | null, preserveCase: boolean): string;
  }
  export function parseReplaceString(replace: string): ReplacePattern;
}

declare module 'monaco-editor/editor/common/core/ranges/lineRange.js' {
  export class LineRange {
    constructor(startLineNumber: number, endLineNumberExclusive: number);
  }
}

declare module 'monaco-editor/editor/common/diff/rangeMapping.js' {
  import type { LineRange } from 'monaco-editor/editor/common/core/ranges/lineRange.js';
  export class DetailedLineRangeMapping {
    constructor(original: LineRange, modified: LineRange, innerChanges: undefined);
  }
}

declare module 'monaco-editor/editor/contrib/*';
declare module 'monaco-editor/editor/browser/*';

declare module 'monaco-editor/base/browser/dom.js' {
  /** Monaco가 아는 창. */
  export function getWindows(): Iterable<{ window: Window }>;
}

declare module 'monaco-editor/base/browser/window.js' {
  /** 창에 번호를 단다. Monaco는 화면 갱신을 창 번호마다 묶는다. */
  export function ensureCodeWindow(window: Window, id: number): void;
}

declare module 'monaco-editor/base/common/lifecycle.js' {
  export class DisposableStore {
    dispose(): void;
  }
}
