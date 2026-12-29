import { render } from 'solid-js/web';
import { afterEach, expect, it, vi } from 'vitest';

vi.mock('./dialog', () => ({ dialogOf: () => ({ id: 'd', tab: 't', kind: 'prompt', message: '이름', defaultText: null, origin: 'http://a' }), answerDialog: vi.fn(async () => undefined) }));
const { DialogBox } = await import('./DialogBox');

let dispose = () => {};
afterEach(() => { dispose(); document.body.innerHTML = ''; vi.restoreAllMocks(); });

const focusAfter = async (o: { focused: boolean; hasFocus: boolean }) => {
  document.body.innerHTML = '<textarea id="mine"></textarea><div id="host"></div>';
  document.getElementById('mine')!.focus();
  vi.spyOn(document, 'hasFocus').mockReturnValue(o.hasFocus);
  dispose = render(() => <DialogBox tabId="t" visible focused={o.focused} />, document.getElementById('host')!);
  await Promise.resolve();
  return document.activeElement?.id === 'mine' ? '치던 칸' : '경고창';
};

// 잡는 결함: 에이전트의 탭에 경고창이 뜨면 사용자가 다른 칸에 치던 글과 엔터가 경고창에 들어간다.
it('leaves the keyboard where the user is typing', async () => {
  expect(await focusAfter({ focused: false, hasFocus: true })).toBe('치던 칸');
  dispose();
  expect(await focusAfter({ focused: true, hasFocus: true })).toBe('치던 칸');
});
// 잡는 결함: 사용자가 페이지를 눌러 띄운 경고창에 바로 답을 칠 수 없다(키가 페이지 웹뷰에 있어 앱 화면은 초점이 없다).
it('takes the keyboard when the user is in the page', async () => {
  expect(await focusAfter({ focused: true, hasFocus: false })).toBe('경고창');
});
