// 새 창의 문서 꾸미기(windowDocument.ts): 창이 닫힐 때 그 창에 예약한 일이 어떻게 되는가.
import { expect, it } from 'vitest';
import type { AppWindow } from '../ui/windows';
import { prepareDocument } from './windowDocument';

// 잡는 결함: 창과 함께 화면 갱신 예약이 사라진다. 터미널은 예약한 갱신이 올 때까지 다음 갱신을 예약하지 않아, 창을 닫아 메인 창으로
// 돌아온 터미널이 빈 화면으로 남는다. 닫히는 중에 예약한 것(탭이 옮겨지기 전에 온 출력)도 같다.
it('runs what a closed window still had scheduled', async () => {
  const frame = document.body.appendChild(document.createElement('iframe'));
  const w = frame.contentWindow as AppWindow;
  // 창이 닫혀 갱신이 더 오지 않는다.
  w.requestAnimationFrame = () => 1;
  w.cancelAnimationFrame = () => undefined;
  const page = prepareDocument(w);
  const ran: string[] = [];
  w.requestAnimationFrame(() => ran.push('before'));
  page.dispose();
  w.requestAnimationFrame(() => ran.push('while closing'));
  await new Promise((r) => requestAnimationFrame(r));
  expect(ran).toEqual(['before', 'while closing']);
});
