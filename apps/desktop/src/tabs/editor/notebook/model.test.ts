// 노트북 파일 읽기 · 쓰기(spec/02 6.3절 노트북 탭: 메타데이터를 그대로 둔다).
import { describe, expect, it } from 'vitest';
import { NotebookWriter, parseNotebook, withType, type Notebook } from './model';

// Jupyter(nbformat.write: indent 1, sort_keys, ensure_ascii False, 끝 줄바꿈)가 쓰는 모양을 손으로 적은 것.
const JUPYTER = `{
 "cells": [
  {
   "cell_type": "markdown",
   "id": "a1",
   "metadata": {
    "tags": [
     "intro"
    ]
   },
   "source": [
    "# 제목\\n",
    "본문"
   ]
  },
  {
   "cell_type": "code",
   "execution_count": 3,
   "id": "b2",
   "metadata": {},
   "outputs": [
    {
     "name": "stdout",
     "output_type": "stream",
     "text": [
      "hi\\n"
     ]
    },
    {
     "data": {
      "application/json": {
       "a": 1
      },
      "image/png": "iVBORw0KGgo=",
      "image/svg+xml": [
       "<svg>\\n",
       "</svg>"
      ],
      "text/plain": [
       "line1\\n",
       "line2"
      ]
     },
     "execution_count": 3,
     "metadata": {},
     "output_type": "execute_result"
    }
   ],
   "source": [
    "print('hi')\\n",
    "x"
   ]
  }
 ],
 "metadata": {
  "kernelspec": {
   "display_name": "Python 3",
   "language": "python",
   "name": "python3"
  }
 },
 "nbformat": 4,
 "nbformat_minor": 5
}
`;

const writer = new NotebookWriter();
const written = (nb: Notebook) => writer.write(nb).join('');

describe('notebook file', () => {
  // 잡는 결함: 셀 하나만 고쳐도 파일 전체 모양(키 순서 · 들여쓰기 · 줄 목록 · 그림은 글 하나 · 끝 줄바꿈)이 바뀌어 diff가 통째로 나오거나,
  // 메타데이터 · 셀 id · 출력의 JSON 값이 사라진다.
  it('writes back exactly what Jupyter wrote and keeps the edited cell as lines', () => {
    const nb = parseNotebook([JUPYTER]);
    expect(nb.cells.map((c) => [c.type, c.source, c.count])).toEqual([
      ['markdown', '# 제목\n본문', null],
      ['code', "print('hi')\nx", 3],
    ]);
    expect(written(nb)).toBe(JUPYTER);
    nb.cells[1].source = "print('hi')\ny";
    expect(written(nb)).toBe(JUPYTER.replace('    "x"\n', '    "y"\n'));
  });

  // 잡는 결함: 코드 셀을 마크다운으로 바꿔도 출력 · 실행 번호가 남아 nbformat 검사에 걸리는 파일을 쓴다.
  it('drops outputs and the execution count when a code cell stops being code', () => {
    const nb = parseNotebook([JUPYTER]);
    nb.cells[1] = withType(nb.cells[1], 'markdown');
    const cell = (JSON.parse(written(nb)) as { cells: Record<string, unknown>[] }).cells[1];
    expect(cell.cell_type).toBe('markdown');
    expect('outputs' in cell || 'execution_count' in cell).toBe(false);
  });
});
