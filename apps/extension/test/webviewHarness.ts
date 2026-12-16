// 렌더된 웹뷰 스크립트를 가짜 DOM에서 실제로 돌려 메시지 처리기를 꺼내는 시험 도구.
// 요소는 어떤 속성을 읽어도 다시 호출 가능한 가짜를 돌려주는 프록시이고, 쓴 값은 기록한다.
export interface Harness {
  /** window에 건 'message' 처리기로 메시지를 넣는다. */
  dispatch(e: { source?: unknown; origin: string; data: unknown }): void;
  /** vs.postMessage로 익스텐션에 보낸 것. */
  posted: Array<Record<string, unknown>>;
  /** `id.prop`으로 쓴 값(마지막). */
  sets: Record<string, unknown>;
  /** `id`에 `addEventListener(type, …)`로 건 처리기를 그 요소의 이벤트로 돌린다. 만든 요소는 태그 이름이 id다. */
  fire(id: string, type: string): void;
  /** iframe의 contentWindow(안쪽 메시지의 발신 창). */
  frameWin: object;
}

export function runWebviewScript(script: string, windowOrigin: string): Harness {
  const handlers: Array<(e: unknown) => void> = [];
  const posted: Array<Record<string, unknown>> = [];
  const sets: Record<string, unknown> = {};
  const listeners: Record<string, Array<(e: unknown) => void>> = {};
  const frameWin = { postMessage: () => undefined };
  const make = (id: string): unknown => {
    const store: Record<string | symbol, unknown> = {};
    const fn = function () { return make(id + '()'); };
    return new Proxy(fn, {
      get(_t, p) {
        if (p === Symbol.toPrimitive) return () => 0;
        if (id === 'frame' && p === 'contentWindow') return frameWin;
        if (p in store) return store[p];
        if (p === 'hidden') return false;
        if (p === 'contains') return () => false;
        if (p === 'addEventListener') return (type: string, h: (e: unknown) => void) => { (listeners[`${id}:${type}`] ??= []).push(h); };
        return make(id + '.' + String(p));
      },
      set(_t, p, v) { store[p] = v; sets[`${id}.${String(p)}`] = v; return true; },
      apply() { return make(id + '()'); },
    });
  };
  const win = {
    origin: windowOrigin,
    addEventListener: (type: string, h: (e: unknown) => void) => { if (type === 'message') handlers.push(h); },
    matchMedia: () => make('mm'),
  };
  const doc = {
    getElementById: (id: string) => make(id),
    querySelector: (s: string) => make(s),
    querySelectorAll: () => [],
    createElement: (t: string) => make(t),
    addEventListener: () => undefined,
    body: make('body'),
    documentElement: make('html'),
  };
  class RO { observe(): void {} disconnect(): void {} }
  const names = ['acquireVsCodeApi', 'window', 'document', 'ResizeObserver', 'setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'getComputedStyle', 'requestAnimationFrame'];
  const args = [
    () => ({ postMessage: (m: Record<string, unknown>) => posted.push(m) }),
    win, doc, RO, () => 0, () => undefined, () => 0, () => undefined, () => make('cs'), () => 0,
  ];
  new Function(...names, script)(...args);
  return {
    dispatch: (e) => handlers.forEach((h) => h(e)),
    posted, sets, frameWin,
    fire: (id, type) => (listeners[`${id}:${type}`] ?? []).forEach((h) => h({ target: make('target'), stopPropagation() {}, preventDefault() {} })),
  };
}
