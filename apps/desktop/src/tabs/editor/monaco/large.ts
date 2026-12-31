// 아주 큰 문서에서 Monaco가 거절하거나 실패하는 일을 되게 한다(spec/02 6.3절 — 크기에 상한이 없다). 웹 엔진은 글자 하나가 2^31자를 넘지 못하고
// 버퍼에도 끝이 있어, 글 전체를 글자 하나로 만드는 길을 모두 나눠서 한다.
// - 되돌리기 기록: Monaco는 바뀐 글을 버퍼 하나에 옮겨 적는다. 큰 변경은 글 그대로 쥔다.
// - 큰 범위 고치기(⌘A 뒤 지우기 · 덮어 치기): 범위를 나눠 고친다.
// - 여러 줄에 걸친 찾기(`\n`이 든 찾기): 범위를 나눠 찾는다.
// - 모두 바꾸기: 나눠서 바꾸고 한 번에 되돌린다.
// - 줄바꿈: 아주 긴 줄을 끝까지 보일 때만 켠다.
// - 비교: Monaco는 50MB부터 견주지 않는다. diff 탭과 같은 백엔드의 비교를 쓴다.
import { SingleModelEditStackData } from 'monaco-editor/editor/common/model/editStack.js';
import { isMultilineRegexSource } from 'monaco-editor/editor/common/model/textModelSearch.js';
import { LineRange } from 'monaco-editor/editor/common/core/ranges/lineRange.js';
import { WorkerBasedDocumentDiffProvider } from 'monaco-editor/editor/browser/widget/diffEditor/diffProviderFactoryService.js';
import { DetailedLineRangeMapping } from 'monaco-editor/editor/common/diff/rangeMapping.js';
import { Range, type editor } from 'monaco-editor/editor/editor.api.js';
import { fsCompare } from '../../../panels/files/api';
import { parseChanges } from '../../diff/rows';

type Model = editor.ITextModel;

/** 한 번에 글자 하나로 꺼내는 가장 긴 범위. */
const SPAN = 64 * 1024 * 1024;

/** 바뀐 글이 이보다 많으면 되돌리기 기록에 글 그대로 쥔다. */
const HELD = 16 * 1024 * 1024;

/** 큰 변경의 기록을 버퍼로 옮기지 않게 한다. */
export function keepLargeChangesAsText(): void {
  const { serialize } = SingleModelEditStackData.prototype;
  const { deserialize } = SingleModelEditStackData;
  SingleModelEditStackData.prototype.serialize = function () {
    const size = this.changes.reduce((n, c) => n + c.oldText.length + c.newText.length, 0);
    return size > HELD ? { byteLength: size * 2, held: this } : serialize.call(this);
  };
  SingleModelEditStackData.deserialize = (source) => ('held' in source ? source.held : deserialize.call(SingleModelEditStackData, source));
}

/** `range`를 `size`글자 안팎으로 나눈 범위들. */
function* parts(model: Model, range: Range, size: number): Generator<Range> {
  const end = model.getOffsetAt(range.getEndPosition());
  let from = range.getStartPosition();
  for (let at = model.getOffsetAt(from) + size; at < end; at += size) {
    const to = model.getPositionAt(at);
    yield Range.fromPositions(from, to);
    from = to;
  }
  yield Range.fromPositions(from, range.getEndPosition());
}

/** `line`에서 시작해 `size`글자 안팎이 되는 마지막 줄. */
export const lastLineOf = (model: Model, line: number, size: number) => {
  const at = model.getOffsetAt({ lineNumber: line, column: 1 }) + size;
  return at >= model.getValueLength() ? model.getLineCount() : Math.max(line, model.getPositionAt(at).lineNumber);
};

/** 여러 줄에 걸친 결과가 나눈 자리를 넘어갈 수 있는 줄 수. */
const REACH = 10_000;

/** 문서의 큰 범위를 다루는 일을 나눠서 하게 한다. `size`는 한 번에 다루는 글자 수. */
export function handleLargeRanges(model: Model, size = SPAN): void {
  const push = model.pushEditOperations;
  model.pushEditOperations = function (before, operations, cursor, ...rest) {
    const split = operations.flatMap((op) => {
      const range = Range.lift(op.range);
      if (range.isEmpty() || model.getValueLengthInRange(range) <= size) return [op];
      // 넣을 글은 첫 범위가 가진다(커서는 그 끝에 선다). 나머지는 지우기만 한다.
      return [...parts(model, range, size)].map((r, i) => (i === 0 ? { ...op, range: r } : { ...op, range: r, text: '' }));
    });
    return push.call(this, before, split, cursor, ...rest);
  };

  // 줄바꿈을 셈할 때 쓴다. 줄마다 따로 꺼내므로 글 전체의 길이로 거절할 까닭이 없다.
  model.getLinesContent = () => (model as Model & { _buffer: { getLinesContent(): string[] } })._buffer.getLinesContent();

  const { findMatches, findNextMatch, findPreviousMatch } = model;
  const spans = (search: string, isRegex: boolean) => (isRegex ? isMultilineRegexSource(search) : search.includes('\n')) && model.getValueLength() > size;

  /** `scope` 안에서 시작하는 결과를 앞에서부터 나눠 찾는다. */
  function* matches(scope: Range, search: string, isRegex: boolean, matchCase: boolean, separators: string | null, capture: boolean) {
    let from = scope.getStartPosition();
    while (from.isBefore(scope.getEndPosition())) {
      const last = Math.min(scope.endLineNumber, lastLineOf(model, from.lineNumber, size));
      const reach = Math.min(scope.endLineNumber, last + REACH);
      const window = new Range(from.lineNumber, from.column, reach, reach === scope.endLineNumber ? scope.endColumn : model.getLineMaxColumn(reach));
      let end = from;
      for (const m of findMatches.call(model, search, window, isRegex, matchCase, separators, capture, 2 ** 30)) {
        if (m.range.startLineNumber > last) break;
        yield m;
        end = m.range.getEndPosition();
      }
      if (last === scope.endLineNumber) return;
      const next = { lineNumber: last + 1, column: 1 };
      from = end.isBefore(next) ? scope.getStartPosition().with(next.lineNumber, next.column) : end;
    }
  }

  model.findMatches = function (this: Model, search: string, scope: unknown, isRegex: boolean, matchCase: boolean, separators: string | null, capture: boolean, limit = 999) {
    if (!spans(search, isRegex)) return findMatches.call(this, search, scope as never, isRegex, matchCase, separators, capture, limit);
    const scopes = Array.isArray(scope) ? scope : [scope && typeof scope === 'object' ? scope : model.getFullModelRange()];
    const out: editor.FindMatch[] = [];
    for (const s of scopes) {
      for (const m of matches(Range.lift(s as Range), search, isRegex, matchCase, separators, capture)) {
        if (out.length >= limit) return out;
        out.push(m);
      }
    }
    return out;
  } as typeof model.findMatches;

  model.findNextMatch = ((search, start, isRegex, matchCase, separators, capture) => {
    if (!spans(search, isRegex)) return findNextMatch.call(model, search, start, isRegex, matchCase, separators, capture);
    const all = model.getFullModelRange();
    // 끝까지 없으면 처음부터 다시 찾는다.
    for (const scope of [all.setStartPosition(start.lineNumber, start.column), all]) {
      for (const m of matches(scope, search, isRegex, matchCase, separators, capture)) return m;
    }
    return null;
  }) as typeof findNextMatch;

  model.findPreviousMatch = ((search, start, isRegex, matchCase, separators, capture) => {
    if (!spans(search, isRegex)) return findPreviousMatch.call(model, search, start, isRegex, matchCase, separators, capture);
    const all = model.getFullModelRange();
    let last: editor.FindMatch | null = null;
    let before: editor.FindMatch | null = null;
    for (const m of matches(all, search, isRegex, matchCase, separators, capture)) {
      if (m.range.getEndPosition().isBeforeOrEqual(start)) before = m;
      else if (before) break;
      last = m;
    }
    return before ?? last;
  }) as typeof findPreviousMatch;
}

/** `attach`가 붙이는 동안 Monaco가 이 문서를 크다고 보지 않게 한다. 크다고 본 문서(20MB, 30만 줄)는 줄바꿈하지 않는다. */
export function wrapLargeWhile(models: Model[], attach: () => void): void {
  const own = models as (Model & { isTooLargeForTokenization?: () => boolean })[];
  for (const m of own) m.isTooLargeForTokenization = () => false;
  try {
    attach();
  } finally {
    for (const m of own) delete m.isTooLargeForTokenization;
  }
}

/** 글 전체를 글자 하나로 꺼내는 일을 Monaco가 거절하는 크기. */
export const isHuge = (model: Model): boolean =>
  // 처음에 컸던 문서는 줄어든 뒤에도 거절한다.
  (model as Model & { isTooLargeForHeapOperation(): boolean }).isTooLargeForHeapOperation() || model.getValueLength() > 256 * 1024 * 1024;

/** 큰 문서에서 모두 바꾸기. `replaced`는 결과 하나를 바꿀 글이다. 되돌리기 한 번으로 돌아온다. */
export function replaceEverywhere(editor: editor.ICodeEditor, found: (scope: Range) => editor.FindMatch[], replaced: (m: editor.FindMatch) => string, size = SPAN): void {
  const model = editor.getModel()!;
  const edits: editor.IIdentifiedSingleEditOperation[] = [];
  let line = 1;
  let column = 1;
  while (line <= model.getLineCount()) {
    const last = lastLineOf(model, line, size);
    const reach = Math.min(model.getLineCount(), last + REACH);
    const hits = found(new Range(line, column, reach, model.getLineMaxColumn(reach))).filter((m) => m.range.startLineNumber <= last);
    let end = { lineNumber: last, column: model.getLineMaxColumn(last) };
    if (hits.length > 0) {
      const reached = hits[hits.length - 1].range.getEndPosition();
      if (reached.lineNumber > last) end = reached;
      const range = new Range(line, column, end.lineNumber, end.column);
      const text = model.getValueInRange(range);
      const base = model.getOffsetAt(range.getStartPosition());
      const out: string[] = [];
      let at = 0;
      for (const m of hits) {
        const from = model.getOffsetAt(m.range.getStartPosition()) - base;
        out.push(text.slice(at, from), replaced(m));
        at = from + model.getValueLengthInRange(m.range);
      }
      out.push(text.slice(at));
      edits.push({ range, text: out.join('') });
    }
    // 마지막 결과가 다음 줄까지 갔으면 그 자리에서 잇는다.
    [line, column] = end.lineNumber > last ? [end.lineNumber, end.column] : [last + 1, 1];
    if (end.lineNumber > last && end.lineNumber === model.getLineCount() && end.column === model.getLineMaxColumn(end.lineNumber)) break;
  }
  if (edits.length === 0) return;
  const seen = editor.getSelection();
  editor.pushUndoStop();
  editor.executeEdits('replaceAll', edits, seen ? [seen] : undefined);
  editor.pushUndoStop();
}

/** 두 문서의 글. */
const pieces = function* (model: Model): Generator<string> {
  const snapshot = model.createSnapshot();
  for (let piece = snapshot.read(); piece !== null; piece = snapshot.read()) if (piece) yield piece;
};

/** 이보다 긴 글은 백엔드가 견준다. */
const COMPARE_MOST = 20 * 1024 * 1024;

/** 비교 화면이 큰 글을 견줄 때 글을 이 기기의 백엔드로 보내 줄로 견주게 한다. */
export function compareLargeInBackend(most = COMPARE_MOST): void {
  const { computeDiff } = WorkerBasedDocumentDiffProvider.prototype;
  WorkerBasedDocumentDiffProvider.prototype.computeDiff = async function (original, modified, options, token) {
    const [a, b] = [original.getValueLength(), modified.getValueLength()];
    // 한쪽이 비면 셀 것이 없다.
    if (Math.max(a, b) <= most || Math.min(a, b) === 0) return computeDiff.call(this, original, modified, options, token);
    const script = await fsCompare(pieces(original), pieces(modified), () => token.isCancellationRequested);
    if (script === null) return { changes: [], identical: false, quitEarly: true, moves: [] };
    const { count, oldAt, newAt, dels, adds } = parseChanges(script);
    const changes = Array.from(
      { length: count },
      (_, c) => new DetailedLineRangeMapping(new LineRange(oldAt[c] + 1, oldAt[c] + dels[c] + 1), new LineRange(newAt[c] + 1, newAt[c] + adds[c] + 1), undefined),
    );
    return { changes, identical: count === 0, quitEarly: false, moves: [] };
  };
}
