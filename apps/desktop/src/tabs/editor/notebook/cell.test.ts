// 노트북 셀의 편집기. 셀은 화면에서 멀어지면 편집기를 걷고 글만 남긴다(Notebook.tsx의 CellEditor).
import { expect, it } from 'vitest';
import { createCell, createModel } from '../monaco/setup';

// 잡는 결함: 걷은 편집기의 높이가 남아, 지나온 셀이 두 배로 늘고 스크롤이 튄다.
it('leaves no height behind when the editor is taken away', () => {
  const host = document.createElement('div');
  const model = createModel(['a\nb\nc']);
  const editor = createCell(host, model);
  expect(parseFloat(host.style.height)).toBeGreaterThan(0);
  editor.dispose();
  model.dispose();
  expect(host.style.height).toBe('');
});
