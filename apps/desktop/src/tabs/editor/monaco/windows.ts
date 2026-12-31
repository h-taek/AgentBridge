// Monaco는 창을 여럿 다룰 수 있지만 창을 알리는 함수를 밖에 내놓지 않는다. 모르는 창의 편집기는 초점이 없는 것으로 쳐 한글 입력과 선택이
// 어긋난다. 그래서 Monaco가 쥔 창 목록에 새 창을 직접 넣고 뺀다.
import { getWindows } from 'monaco-editor/base/browser/dom.js';
import { ensureCodeWindow } from 'monaco-editor/base/browser/window.js';
import { DisposableStore } from 'monaco-editor/base/common/lifecycle.js';
import { everyWindow } from '../../../ui/windows';

type Known = Map<number, { window: Window; disposables: DisposableStore }>;

/** 목록 자체는 `getWindows()`가 그 `values()`를 부르는 순간에만 보인다. */
function windowList(): Known {
  const { values } = Map.prototype;
  let list: Known | undefined;
  Map.prototype.values = function (this: Known) {
    list = this;
    return values.call(this);
  } as typeof values;
  try {
    getWindows();
  } finally {
    Map.prototype.values = values;
  }
  return list!;
}

let next = 2;

export function knowWindows(): void {
  const list = windowList();
  everyWindow((window, id) => {
    if (id === null) return;
    const n = next++;
    ensureCodeWindow(window, n);
    const disposables = new DisposableStore();
    list.set(n, { window, disposables });
    return () => {
      list.delete(n);
      disposables.dispose();
    };
  });
}
