// 앱 화면을 그리는 창들: 메인 창과, 메인 화면이 연 새 창(spec/02 6.1절). 새 창의 문서는 비어 있고 메인 화면의 코드가 그 안에 그린다.
// 그래서 `window`와 `document`는 늘 메인 창의 것이다. 새 창에도 그리는 코드는 요소가 속한 창(winOf)이나 컴포넌트가 놓인 창(useWindow)을 쓴다.
// - 창 밖의 요소를 가려야 하면 `instanceof` 대신 tagName · nodeType을 본다(새 창 문서가 만든 요소는 그 창의 클래스다).
// - requestAnimationFrame · ResizeObserver는 그 창의 것을 쓴다. 메인 창이 가려지면 메인 창의 것은 멈춘다.
import { createContext, createEffect, createSignal, onCleanup, useContext, type Accessor } from 'solid-js';

/** 새 창의 id. null이면 메인 창이다. */
export type WindowId = string | null;
export type AppWindow = Window & typeof globalThis;

const main = window as AppWindow;
const [opened, setOpened] = createSignal<ReadonlyMap<string, AppWindow>>(new Map());

/** 그 창의 Window. 아직 열리지 않았거나 닫혔으면 undefined. */
export const windowById = (id: WindowId): AppWindow | undefined => (id === null ? main : opened().get(id));

/** 그 Window의 창 id. */
export const windowIdOf = (w: AppWindow): WindowId => {
  for (const [id, x] of opened()) if (x === w) return id;
  return null;
};

/** 띄운 창을 적어 둔 것(메뉴 · 알림 등)이 `id` 창에 보이는가. 닫힌 창에 떠 있던 것은 메인 창이 이어 보인다. */
export const shownIn = (x: { window: WindowId } | null, id: WindowId): boolean => x !== null && (windowById(x.window) ? x.window : null) === id;

let focused: () => WindowId = () => null;
/** 초점이 있는 창을 아는 쪽(state/store)이 한 번 건다. */
export function setFocusSource(fn: () => WindowId): void {
  focused = fn;
}
/** 초점이 있는 창의 id. 열려 있지 않으면 메인 창이다. */
export const activeWindowId = (): WindowId => {
  const id = focused();
  return id !== null && opened().has(id) ? id : null;
};
/** 초점이 있는 창. */
export const activeWindow = (): AppWindow => windowById(activeWindowId())!;

export const winOf = (node: Node): AppWindow => (node.ownerDocument?.defaultView ?? main) as AppWindow;
export const isElement = (target: unknown): target is HTMLElement => (target as Node | null)?.nodeType === 1;
export const isTextField = (el: Element | null | undefined): boolean =>
  !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || (el as HTMLElement).isContentEditable);

// ─── 창마다 거는 일 ───

type Setup = (w: AppWindow, id: WindowId) => (() => void) | void;
const setups = new Set<Setup>();
const undo = new Map<Setup, Map<WindowId, () => void>>();

function run(fn: Setup, w: AppWindow, id: WindowId): void {
  const off = fn(w, id);
  if (off) undo.get(fn)!.set(id, off);
}

/** 지금 있는 창과 앞으로 열릴 창마다 `fn`을 한 번 부른다. `fn`이 돌려준 함수는 그 창이 닫힐 때 부른다. */
export function everyWindow(fn: Setup): () => void {
  setups.add(fn);
  undo.set(fn, new Map());
  run(fn, main, null);
  for (const [id, w] of opened()) run(fn, w, id);
  return () => {
    setups.delete(fn);
    for (const off of undo.get(fn)?.values() ?? []) off();
    undo.delete(fn);
  };
}

/** 새 창의 문서가 준비됐다. */
export function addWindow(id: string, w: AppWindow): void {
  for (const fn of setups) run(fn, w, id);
  setOpened((m) => new Map(m).set(id, w));
}

/** 새 창을 닫는다. */
export function removeWindow(id: string): void {
  for (const byWindow of undo.values()) {
    byWindow.get(id)?.();
    byWindow.delete(id);
  }
  setOpened((m) => {
    const next = new Map(m);
    next.delete(id);
    return next;
  });
}

// ─── 컴포넌트가 놓인 창 ───

/** 컴포넌트가 지금 놓인 창. 탭 몸체는 옮겨질 때 값이 바뀐다(요소를 옮긴 뒤에). */
export const WindowContext = createContext<Accessor<AppWindow>>(() => main);
export const useWindow = (): Accessor<AppWindow> => useContext(WindowContext);

/** 컴포넌트가 놓인 창의 이벤트를 듣는다. 다른 창으로 옮겨지면 따라간다. */
export function onWindow<K extends keyof WindowEventMap>(type: K, fn: (e: WindowEventMap[K]) => void, capture = false): void {
  const win = useWindow();
  createEffect(() => {
    const w = win();
    w.addEventListener(type, fn, capture);
    onCleanup(() => w.removeEventListener(type, fn, capture));
  });
}

/** 요소의 크기가 바뀌면 부른다(처음 한 번 포함). 다른 창으로 옮겨지면 그 창에서 다시 잰다. */
export function onResize(el: () => Element | undefined, fn: ResizeObserverCallback): void {
  const win = useWindow();
  createEffect(() => {
    const target = el();
    if (!target) return;
    const observer = new (win().ResizeObserver)(fn);
    observer.observe(target);
    onCleanup(() => observer.disconnect());
  });
}
