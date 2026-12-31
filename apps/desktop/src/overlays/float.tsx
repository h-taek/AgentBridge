// 스스로 body에 붙는 창(검색 창 · 원격 연결 · 첨부 보기 · 업데이트 안내)의 자리. 띄울 때 초점이 있는 창에 놓는다(spec/02 6.1절).
// 놓인 창이 닫히면 메인 창으로 옮겨 이어 보인다.
import { createSignal, type JSX } from 'solid-js';
import { render } from 'solid-js/web';
import { WindowContext, activeWindow, everyWindow, winOf } from '../ui/windows';

/** `view`를 그릴 자리를 만든다. 돌려받은 함수는 그 자리를 초점이 있는 창으로 옮긴다(띄우기 바로 앞에 부른다). */
export function createFloat(view: () => JSX.Element, className = ''): () => void {
  const host = document.createElement('div');
  host.className = className;
  const [win, setWin] = createSignal(winOf(document));
  const put = (w: ReturnType<typeof activeWindow>) => {
    if (host.parentNode === w.document.body) return;
    w.document.body.appendChild(host);
    setWin(() => w);
  };
  put(winOf(document));
  render(() => <WindowContext.Provider value={win}>{view()}</WindowContext.Provider>, host);
  everyWindow((w) => () => {
    if (win() === w) put(winOf(document));
  });
  return () => put(activeWindow());
}
