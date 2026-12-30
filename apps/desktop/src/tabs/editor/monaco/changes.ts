// 문서가 바뀐 곳을 줄로 옮긴다. 줄을 기억하는 곳들(표의 색인, 섞인 줄 끝)이 함께 쓴다.
import type { editor } from 'monaco-editor/editor/editor.api.js';

/** 바뀐 줄들을 뒤에서부터 준다. 자리는 바뀌기 전의 것이고, `added`는 새 글의 줄바꿈 수다. */
export function linesChanged(e: editor.IModelContentChangedEvent): { start: number; column: number; end: number; added: number }[] {
  return e.changes
    .map(({ range, text }) => {
      let added = 0;
      for (let at = text.indexOf('\n'); at !== -1; at = text.indexOf('\n', at + 1)) added++;
      return { start: range.startLineNumber, column: range.startColumn, end: range.endLineNumber, added };
    })
    .sort((a, b) => b.start - a.start || b.column - a.column);
}
