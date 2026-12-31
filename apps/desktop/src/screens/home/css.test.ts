// @vitest-environment node
// 보드 CSS는 호스트 앱 안에서도 쓰인다(데스크톱 셸에도 .card가 있다). 모든 규칙이 .board-view 아래에 있어야 서로 번지지 않는다.
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const css = readFileSync(new URL('../../../../../packages/ui/src/board/board.css', import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');

describe('board.css', () => {
  it('모든 규칙의 선택자가 .board-view로 시작한다', () => {
    const selectors: string[] = [];
    let depth = 0;
    let buf = '';
    for (const ch of css) {
      if (ch === '{') {
        if (depth === 0) selectors.push(...buf.split(',').map((s) => s.trim()));
        depth++;
        buf = '';
      } else if (ch === '}') {
        depth--;
        buf = '';
      } else if (depth === 0) buf += ch;
    }
    expect(selectors.length).toBeGreaterThan(20);
    expect(selectors.filter((s) => !s.startsWith('.board-view'))).toEqual([]);
  });
});
