// diff 탭 줄 메모 → 세션에 보낼 글(spec/02 6.6절). 파일·줄·코드를 <agentbridge-diff-note> 블록으로 싣고 메모를 뒤에 붙인다.
//
// 불변식:
//   - 값은 한 줄로 접고 개행과 `<`를 이스케이프한다(viewer 요소 블록과 같다). 구분자가 깨지는 것을 막는다.
//   - 코드는 DIFF_CODE_MAX자(접은 뒤)를 넘으면 자르고 `…`을 붙인다.

export const DIFF_CODE_MAX = 200;

export interface DiffNote {
  /** 워크스페이스 기준 경로. */
  file: string;
  startLine: number;
  endLine: number;
  /** 줄 번호가 가리키는 쪽. 새 파일(`new`)이나 옛 파일(`old`). */
  side: 'new' | 'old';
  /** 그 줄들의 글. 여러 줄이면 개행으로 잇는다. */
  code: string;
  note: string;
}

function foldValue(s: string): string {
  return s.replace(/\r?\n/g, '\\n').replace(/</g, '&lt;');
}

export function buildDiffNotePrompt(n: DiffNote): string {
  const sideText = n.side === 'new' ? '새 파일 쪽' : '옛 파일 쪽';
  let code = foldValue(n.code);
  if (code.length > DIFF_CODE_MAX) code = code.slice(0, DIFF_CODE_MAX) + '…';
  const block = [
    '<agentbridge-diff-note>',
    `파일: ${foldValue(n.file)}`,
    `줄: ${n.startLine}-${n.endLine} (${sideText})`,
    `코드: ${code}`,
    '</agentbridge-diff-note>',
  ].join('\n');
  return n.note ? `${block}\n${n.note}` : block;
}
